//! What a kind can capture and adding one of it, sent as `source.targets` and
//! `source.add` (ADR-0168 step 4): Add source, the Source tab and Settings › Global
//! sources. A picker entry runs the OS picker on the host (`Command::PickSource`).

use std::rc::Rc;

use rbs_api::Command as C;
use rbs_api::request as rq;
use rbs_api::{ApiError, Response};
use rbs_app::studio_host::{ApiReply, Command, SourceKind, Target, kind_for_api, kind_from_api};
use slint::{ModelRc, SharedString, VecModel};

use super::{Globals, StudioUi, set_rows};

/// Shared Slint models for the Settings › Global sources picker, attached once per
/// window and diff-updated in place so `StudioUi::push` does not allocate a fresh
/// `VecModel` on every sync.
#[derive(Default)]
pub(super) struct GlobalSourceModels {
    kind_names: Rc<VecModel<SharedString>>,
    options: Rc<VecModel<SharedString>>,
}

impl GlobalSourceModels {
    pub(super) fn attach(&self, g: &Globals<'_>) {
        g.sources
            .set_global_kind_names(ModelRc::from(self.kind_names.clone()));
        g.sources
            .set_global_options(ModelRc::from(self.options.clone()));
    }

    pub(super) fn sync(&self, kinds: Vec<SharedString>, options: Vec<SharedString>) {
        set_rows(&self.kind_names, kinds);
        set_rows(&self.options, options);
    }
}

pub(super) fn initial_canvas(
    canvas: (rbs_core::media::Size, rbs_core::timing::FrameRate),
) -> rbs_app::canvas_profile::CanvasProfile {
    rbs_app::canvas_profile::CanvasProfile {
        width: canvas.0.width,
        height: canvas.0.height,
        fps: super::whole_fps(canvas.1),
        ..rbs_app::canvas_profile::CanvasProfile::new()
    }
}

/// The ticket of every `source.targets` call: the answer names its kind.
pub(super) const TARGETS_TICKET: u64 = u64::MAX - 3;

impl StudioUi {
    /// Asks what `kind` can capture; the answer fills the lists that show the kind.
    pub(super) fn list_kind_targets(&self, kind: SourceKind) {
        let Some(kind) = kind_for_api(kind) else {
            return;
        };
        let call = C::SourceTargets(rq::TargetsParams {
            type_id: None,
            kind: Some(kind),
        });
        self.call_as(call, ApiReply::Ticket(TARGETS_TICKET));
    }

    /// The answer to [`Self::list_kind_targets`]; a refusal is on the error bar.
    pub(super) fn targets_answer(&mut self, result: Result<Response, ApiError>) {
        if let Ok(Response::Targets(list)) = result {
            let kind = kind_from_api(list.kind);
            let targets = list.targets.into_iter().map(Target::from_api).collect();
            self.targets_listed(kind, targets);
        }
    }

    /// Adds a new source of `kind` capturing `target`: with its sound, as a global
    /// source, or through the OS picker for a picker entry. The host asks the OS
    /// permission first when the kind needs it.
    pub(super) fn add_target(&self, kind: SourceKind, target: Target, audio: bool, global: bool) {
        if target.picker {
            self.send(Command::PickSource {
                kind,
                adapter: target.adapter,
            });
            return;
        }
        let Some(api_kind) = kind_for_api(kind) else {
            return;
        };
        self.call(C::SourceAdd(rq::AddSource {
            type_id: Default::default(),
            kind: Some(api_kind),
            adapter: target.adapter,
            target: target.target,
            name: None,
            scene: None,
            global,
            with_audio: audio,
            text: None,
            stamp: None,
            path: None,
            url: None,
        }));
    }

    /// What `kind` can capture, in OS order: the Add source picker, Settings ›
    /// Global sources and the Source tab show it when they show that kind.
    fn targets_listed(&mut self, kind: SourceKind, list: Vec<Target>) {
        if let Some(p) = &mut self.add_picker
            && p.answer(kind, &list)
        {
            self.picker_dirty = true;
            self.ask_picker_pictures();
        }
        let picked = self.kind_list.get(self.global_kind as usize).copied();
        if picked == Some(kind) {
            self.global_targets = list.clone();
            self.refresh_global_existing();
        }
        // The Source tab's list is for the source whose kind this is.
        let for_kind = self
            .source_targets_for
            .and_then(|id| self.rows.iter().find(|r| r.id == id))
            .and_then(|r| r.kind);
        if for_kind == Some(kind) {
            self.source_target_list = list.clone();
            self.refresh_source_targets();
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // Tests fail by panicking.

    use rbs_api::request::TargetList;
    use rbs_api::types::{AddOnInfo, AddOnList, AddOnStatus, CaptureTarget};

    use super::*;

    /// The fixed tickets carry the edit mark's bit, so the answer of each must still
    /// reach its own list (a Mac check found Add source empty).
    #[test]
    fn target_and_add_on_answers_reach_their_lists() {
        let (mut ui, d) = super::super::tests::ui("target-answer");
        ui.add_picker = Some(super::super::add_picker::AddPicker::for_kind(
            SourceKind::Screen,
        ));
        let screen = CaptureTarget {
            name: "Display 1".into(),
            adapter: "test".into(),
            target: "1".into(),
            ..CaptureTarget::default()
        };
        let mut out = super::super::Applied::default();
        ui.api_answer(
            TARGETS_TICKET,
            Ok(Response::Targets(TargetList {
                type_id: Default::default(),
                kind: rbs_api::types::SourceKind::Screen,
                targets: vec![screen],
            })),
            &mut out,
        );
        assert_eq!(ui.add_picker.as_ref().unwrap().rows().len(), 1);
        ui.api_answer(
            super::super::add_calls::ADD_ONS_TICKET,
            Ok(Response::AddOnList(AddOnList {
                add_ons: vec![AddOnInfo {
                    id: "org.example.one".into(),
                    kind: "runtime".into(),
                    name: "One".into(),
                    summary: String::new(),
                    version: "1".into(),
                    size: None,
                    unpacked_size: None,
                    available: false,
                    status: AddOnStatus::NotInstalled,
                }],
                language_list: Default::default(),
            })),
            &mut out,
        );
        assert_eq!(ui.add_ons.add_ons.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }
}
