//! Control API answers for the additions of protocol 1.100: the voice chain, the
//! stinger file and `source.add` with a shape, a file or an address (ADR-0164
//! decision 6; routed by `ApiTarget::run`).

use super::*;
use rbs_ui::text::Message;

impl ApiTarget<'_> {
    pub(super) fn answer_add(&mut self, command: rbs_api::Command) -> Result<Response, ApiError> {
        use rbs_api::Command as C;
        let notify = self.notify;
        let host = &mut *self.host;
        match command {
            C::FilterAddVoiceChain(p) => {
                if host
                    .add_voice_chain(SourceId::from_raw(p.source))
                    .map_err(|e| refused(&e))?
                {
                    host.apply(notify);
                }
                Ok(Response::Done(Empty {}))
            }
            C::CollectionSetStingerFile(p) => {
                let path = std::path::Path::new(&p.path);
                if path.is_relative() {
                    return Err(api_error_of(
                        ErrorKind::InvalidParams,
                        &Message::source_stinger_file_needs_absolute_path(),
                    ));
                }
                let id = host.set_stinger_file(path).map_err(|e| refused(&e))?;
                host.apply(notify);
                Ok(Response::SourceAdded(host.source_added(id)))
            }
            C::EditUndoDelete => {
                let delete = host
                    .edits
                    .history
                    .next_undo()
                    .is_some_and(|s| matches!(s.kind, EditKind::Delete | EditKind::Remove));
                if !delete {
                    return Err(api_error_of(
                        ErrorKind::Conflict,
                        &Message::source_newest_step_delete_remove_from(),
                    ));
                }
                host.step(true, notify);
                Ok(Response::Done(Empty {}))
            }
            C::CanvasRehearse(p) => {
                if p.canvas == OutputCanvas::Vertical {
                    return Err(api_error_of(
                        ErrorKind::InvalidParams,
                        &Message::source_vertical_canvas_has_preview_picture(),
                    ));
                }
                host.rehearse()?;
                Ok(Response::Done(Empty {}))
            }
            C::AddonUpdate(r) => host
                .addon_update(&r.id, notify)
                .map(|()| Response::Done(Empty {})),
            // Routed elsewhere by `ApiTarget::run`.
            _ => Err(rbs_api::control::unsupported(&command)),
        }
    }

    /// `source.add` with `stamp`, `path` or `url`: a shape, an image or media file, or
    /// a browser page, placed as the window's Add source places it.
    pub(super) fn add_made(
        &mut self,
        p: rbs_api::request::AddSource,
    ) -> Result<Response, ApiError> {
        use api::SourceKind as K;
        use rbs_api::request::Stamp;
        let invalid = |text: &str| ApiError::new(ErrorKind::InvalidParams, text);
        let kind = named_kind(p.kind, p.type_id.as_deref())?;
        let fits = match kind {
            K::Color => p.stamp.is_some() && p.path.is_none() && p.url.is_none(),
            K::Image | K::Media | K::Slideshow => {
                p.path.is_some() && p.stamp.is_none() && p.url.is_none()
            }
            K::Browser => p.url.is_some() && p.stamp.is_none() && p.path.is_none(),
            _ => false,
        };
        if !fits || p.text.is_some() {
            return Err(invalid(
                "stamp is for a color source, path for an image or media file or a slide show's folder, url for a browser page",
            ));
        }
        if p.global || p.with_audio {
            return Err(invalid("a shape, a file or a page is added to one scene"));
        }
        if p.path.is_some() && !(p.adapter.is_empty() && p.target.is_empty()) {
            return Err(invalid("give either a path or a target"));
        }
        if p.path
            .as_deref()
            .is_some_and(|f| std::path::Path::new(f).is_relative())
        {
            return Err(invalid("the file needs an absolute path"));
        }
        let notify = self.notify;
        let host = &mut *self.host;
        if kind == K::Browser && host.browser_needs_engine() {
            let mut data = serde_json::Map::new();
            data.insert("reason".into(), "needs_addon".into());
            data.insert("addon".into(), crate::add_ons::BROWSER_ENGINE.into());
            return Err(ApiError::with_data(
                ErrorKind::Failed,
                Message::source_browser_engine_add_installed().english(),
                data,
            ));
        }
        let name = p.name.as_deref().filter(|n| !n.trim().is_empty());
        let id = host.placing_into(p.scene, |h| match (p.stamp, p.path.as_deref()) {
            (Some(stamp), _) => {
                let kind = match stamp {
                    Stamp::Circle => 0,
                    Stamp::Square => 1,
                    Stamp::Rectangle => 2,
                    Stamp::RoundedRectangle => 3,
                    Stamp::Ellipse => 4,
                    Stamp::Triangle => 5,
                    Stamp::Arrow => 6,
                };
                h.add_stamp(kind, name).map_err(|e| refused(&e))
            }
            (None, Some(file)) if kind == K::Image => h
                .add_image_file(std::path::Path::new(file), name)
                // The decoder's words never name the path (ADR-0074 decision 9).
                .map_err(|e| refused(&e)),
            (None, Some(folder)) if kind == K::Slideshow => h
                .add_slideshow_folder(std::path::Path::new(folder), name)
                .map_err(|e| refused(&e)),
            (None, Some(file)) => h
                .add_media_file(std::path::Path::new(file), name)
                .map_err(|e| refused(&e)),
            (None, None) => h
                .add_browser_page(p.url.as_deref().unwrap_or_default(), name)
                .map_err(|e| refused(&e)),
        })?;
        host.apply(notify);
        Ok(Response::SourceAdded(host.source_added(id)))
    }
}

impl ApiTarget<'_> {
    /// `source.add` of an SRT source by `type_id`, with an optional `url` that is
    /// parsed and dropped (ADR-0275).
    pub(super) fn add_srt(&mut self, p: rbs_api::request::AddSource) -> Result<Response, ApiError> {
        if p.global || p.with_audio || p.text.is_some() || p.stamp.is_some() || p.path.is_some() {
            return Err(ApiError::new(
                ErrorKind::InvalidParams,
                "an SRT source takes a url or nothing, in one scene",
            ));
        }
        let notify = self.notify;
        let host = &mut *self.host;
        let id = host.placing_into(p.scene, |h| {
            h.add_srt_source(p.url.as_deref(), p.name.as_deref())
                .map_err(|e| refused(&e))
        })?;
        host.apply(notify);
        Ok(Response::SourceAdded(host.source_added(id)))
    }
}

impl ApiTarget<'_> {
    /// `source.add` of a sound file by `type_id` with its absolute `path` (ADR-0277
    /// decision 2), placed as the window's Add source places it.
    pub(super) fn add_audio_file(
        &mut self,
        p: rbs_api::request::AddSource,
    ) -> Result<Response, ApiError> {
        let invalid = |text: &str| ApiError::new(ErrorKind::InvalidParams, text);
        let Some(file) = p.path.as_deref() else {
            return Err(invalid("a sound file source needs a path"));
        };
        if p.global
            || p.with_audio
            || p.text.is_some()
            || p.stamp.is_some()
            || p.url.is_some()
            || !(p.adapter.is_empty() && p.target.is_empty())
        {
            return Err(invalid("a sound file source takes a path, in one scene"));
        }
        if std::path::Path::new(file).is_relative() {
            return Err(invalid("the file needs an absolute path"));
        }
        let notify = self.notify;
        let host = &mut *self.host;
        let name = p.name.as_deref().filter(|n| !n.trim().is_empty());
        let id = host.placing_into(p.scene, |h| {
            h.add_audio_file(std::path::Path::new(file), name)
                .map_err(|e| refused(&e))
        })?;
        host.apply(notify);
        Ok(Response::SourceAdded(host.source_added(id)))
    }
}

/// A `conflict` with `data.reason` (ADR-0164 decision 6).
fn conflict(reason: &str, text: &str) -> ApiError {
    let mut data = serde_json::Map::new();
    data.insert("reason".into(), reason.into());
    ApiError::with_data(ErrorKind::Conflict, text, data)
}

impl Host {
    /// `canvas.rehearse` (ADR-0135 decision 11): plays the transition on the Preview
    /// picture, or says why not.
    fn rehearse(&mut self) -> Result<(), ApiError> {
        if self.preview().is_none() {
            return Err(conflict(
                "not_studio_mode",
                &Message::source_studio_mode_off().english(),
            ));
        }
        if self.studio.rehearsing() {
            return Err(conflict(
                "rehearsing",
                &Message::source_rehearsal_playing().english(),
            ));
        }
        if self.studio.transition_running(self.canvas) {
            return Err(conflict(
                "transition_running",
                &Message::source_transition_running_holding().english(),
            ));
        }
        if !self.studio.has_preview_picture() {
            return Err(api_error_of(
                ErrorKind::Failed,
                &Message::source_there_preview_picture_rehearse(),
            ));
        }
        if !self.studio.rehearsal_has_duration() {
            return Err(conflict(
                "no_duration",
                &Message::source_cut_transition_0_s_has().english(),
            ));
        }
        match self.studio.rehearse(&self.adapters.sources) {
            Ok(_) => Ok(()),
            Err(e) => Err(ApiError::new(
                ErrorKind::Failed,
                format!("The rehearsal could not start: {e}"),
            )),
        }
    }
}
