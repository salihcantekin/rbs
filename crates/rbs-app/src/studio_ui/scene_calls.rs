//! Scene and transition operations of the window, sent as control API commands
//! (ADR-0163 step 1): the Scenes panel, its row menu and the studio mode controls.

use rbs_api::Command as C;
use rbs_api::request as rq;
use rbs_api::types as api;
use rbs_app::option_lists::TRANSITION_KINDS;
use rbs_app::studio_host::ApiReply;

use super::StudioUi;

impl StudioUi {
    pub fn add_scene(&mut self) {
        self.deleted.clear();
        self.call(C::SceneAdd(rq::AddScene { name: None }));
    }

    /// Copies a scene; it does not go on air.
    pub fn duplicate_scene(&mut self, id: i32) {
        self.duplicate(id, api::DuplicateSources::Shared);
    }

    /// Duplicate scene with new sources (ADR-0133 decision 4).
    pub fn duplicate_scene_with_copies(&mut self, id: i32) {
        self.duplicate(id, api::DuplicateSources::Copied);
    }

    fn duplicate(&mut self, id: i32, sources: api::DuplicateSources) {
        self.deleted.clear();
        self.call(C::SceneDuplicate(rq::DuplicateScene {
            scene: id as u32,
            sources,
        }));
    }

    pub fn remove_scene(&mut self, id: i32) {
        self.deleted.clear();
        self.call(C::SceneRemove(rq::SceneRef { scene: id as u32 }));
    }

    pub fn rename_scene(&mut self, id: i32, name: &str) {
        self.deleted.clear();
        self.call(C::SceneRename(rq::RenameScene {
            scene: id as u32,
            name: name.to_owned(),
        }));
    }

    /// Makes a scene active or inactive (ADR-0195); the host refuses one on air.
    pub fn set_scene_active(&mut self, id: i32, active: bool) {
        self.deleted.clear();
        self.call(C::SceneSetActive(rq::SetSceneActive {
            scene: id as u32,
            active,
        }));
    }

    /// Next (1) or previous (-1) active scene (ADR-0195 decision 2).
    pub fn step_scene(&mut self, step: i32) {
        self.call(C::SceneStep(rq::StepScene { step }));
    }

    /// The scene at 1-based slot `n` of the active scenes.
    pub fn scene_position(&mut self, n: u32) {
        self.call(C::ScenePosition(rq::ScenePosition { n }));
    }

    pub fn move_scene(&mut self, id: i32, direction: rq::LayerDirection) {
        self.deleted.clear();
        self.call(C::SceneMove(rq::MoveScene {
            scene: id as u32,
            direction: Some(direction),
            to_scene: None,
        }));
    }

    /// Makes `path` the stinger: a new media source no scene places (ADR-0140).
    pub fn set_stinger_file(&mut self, path: &std::path::Path) {
        self.call(C::CollectionSetStingerFile(rq::SetStingerFile {
            path: path.display().to_string(),
        }));
    }

    /// Rehearse on Preview (ADR-0135 decision 11): the transition on the Preview
    /// picture only.
    pub fn rehearse(&mut self) {
        if self.studio_mode {
            let call = C::CanvasRehearse(Default::default());
            self.call_as(call, ApiReply::QuietIf(rbs_api::ErrorKind::Conflict));
        }
    }

    /// The undo toast's Undo: the newest step, if it is a delete.
    pub fn undo_delete(&mut self) {
        self.deleted.clear();
        let quiet = ApiReply::QuietIf(rbs_api::ErrorKind::Conflict);
        self.call_as(C::EditUndoDelete, quiet);
    }

    /// Puts scene `id` where scene `to` is in the scene list (a row dragged onto
    /// another).
    pub fn move_scene_to(&mut self, id: i32, to: i32) {
        self.deleted.clear();
        self.call(C::SceneMove(rq::MoveScene {
            scene: id as u32,
            direction: None,
            to_scene: Some(to as u32),
        }));
    }

    /// A scene's transition into it (ADR-0135): `kind` -1 the collection's, else the
    /// rail's index; `duration_ms` -1 the kind's own duration.
    pub fn set_scene_transition(&mut self, id: i32, kind: i32, duration_ms: i32) {
        self.call(C::SceneSetTransition(scene_transition_request(
            id,
            kind,
            duration_ms,
        )));
    }

    /// The transition kind from the rail (ADR-0128): `0` Cut, `1` Fade, `2` Move,
    /// `3` Swipe, `4` Slide, `5` Stinger (ADR-0140). On a slot whose kind is not
    /// installed every pick is sent, Cut included: it names the kind by id, which
    /// replaces the missing kind (ADR-0221 decision 10).
    pub fn set_transition_kind(&mut self, index: i32) {
        let mut t = self.transition;
        t.kind = TRANSITION_KINDS.at_or(index, rbs_scene::TransitionKind::Move);
        if t != self.transition || self.missing_transition().kind.is_some() {
            self.call(C::CollectionSetTransition(kind_pick(
                &self.transition,
                &t,
                Slot::Kind,
            )));
        }
    }

    /// The kind a scene switch uses outside studio mode (Scene menu, ADR-0153); a
    /// missing kind is replaced as on the rail.
    pub fn set_direct_transition(&mut self, kind: rbs_scene::TransitionKind) {
        let mut t = self.transition;
        t.direct = kind;
        if t != self.transition || self.missing_transition().direct.is_some() {
            self.call(C::CollectionSetTransition(kind_pick(
                &self.transition,
                &t,
                Slot::Direct,
            )));
        }
    }

    /// The collection's transition, its missing kind ids and the glide's duration,
    /// for the Scene menu's choices outside studio mode.
    pub fn direct_transition(&self) -> (rbs_scene::CollectionTransition, bool, u32) {
        (
            self.transition,
            self.missing_transition().direct.is_some(),
            self.glide.duration_ms,
        )
    }

    /// Whether the rail's kind is not installed (it plays as a Cut, ADR-0221).
    pub(super) fn transition_missing(&self) -> bool {
        self.missing_transition().kind.is_some()
    }

    /// The stored ids of the collection's transition kinds that are not installed,
    /// as the scene list last brought them (ADR-0221); none before the first list.
    fn missing_transition(&self) -> rbs_scene::MissingTransitions {
        self.scene_list
            .as_ref()
            .map(|l| l.missing_transitions.clone())
            .unwrap_or_default()
    }

    /// Collection glide defaults (ADR-0100).
    pub fn set_glide(&mut self, duration_ms: i32, easing: i32) {
        let ease = rbs_app::option_lists::EASING.at_or(easing, rbs_scene::GlideEasing::EaseInOut)
            != rbs_scene::GlideEasing::Linear;
        self.send_glide(duration_ms.clamp(0, 5_000) as u32, ease);
    }

    /// The collection glide's duration and whether it eases in and out.
    pub(super) fn send_glide(&self, duration_ms: u32, ease: bool) {
        self.call(C::CollectionSetGlide(rq::SetCollectionGlide {
            duration_ms,
            easing: if ease {
                api::GlideEasing::EaseInOut
            } else {
                api::GlideEasing::Linear
            },
        }));
    }

    /// The T-bar moved to `t` (ADR-0135 decision 1). Quiet: a step that arrives after
    /// studio mode ended is ignored, as before (ADR-0163 decision 2).
    pub fn transition_progress(&mut self, t: f32) {
        if self.studio_mode {
            self.call_as(
                C::CanvasTransitionProgress(rq::TransitionProgress {
                    canvas: None,
                    t: t.clamp(0.0, 1.0),
                }),
                ApiReply::Quiet,
            );
        }
    }

    /// The transition: the preview scene goes on air (ADR-0061).
    pub fn transition(&mut self) {
        if self.studio_mode {
            self.call(C::CanvasTransition(rq::TransitionOnce::default()));
        }
    }
}

impl StudioUi {
    /// Sends the parts of `t` that differ from the transition the window last saw as
    /// `collection.set_transition` (ADR-0163): a change made elsewhere meanwhile to
    /// another part is kept.
    pub(super) fn send_transition(&self, t: rbs_scene::CollectionTransition) {
        self.call(C::CollectionSetTransition(transition_patch(
            &self.transition,
            &t,
        )));
    }
}

/// Which kind of the collection's transition a pick sets.
#[derive(Clone, Copy)]
enum Slot {
    /// The studio mode kind (the rail).
    Kind,
    /// The kind outside studio mode (the Scene menu).
    Direct,
}

/// The `collection.set_transition` request for a kind the user picked: the kind is
/// named by its type id, so a pick replaces a missing kind, even when it is Cut
/// (ADR-0221 decisions 10 and 12). Other parts that differ ride along as in
/// [`transition_patch`].
fn kind_pick(
    old: &rbs_scene::CollectionTransition,
    new: &rbs_scene::CollectionTransition,
    slot: Slot,
) -> rq::SetCollectionTransition {
    let mut p = transition_patch(old, new);
    match slot {
        Slot::Kind => {
            p.kind = None;
            p.kind_id = Some(transition_kind(new.kind).type_id().to_owned());
        }
        Slot::Direct => {
            p.direct_kind = None;
            p.direct_kind_id = Some(transition_kind(new.direct).type_id().to_owned());
        }
    }
    p
}

/// The `scene.set_transition` request of the scene card: `kind` -1 the collection's,
/// else the rail's index; `duration_ms` -1 the kind's own. A kind is named by its type
/// id, so picking one replaces a missing kind, Cut included (ADR-0221 decision 10).
fn scene_transition_request(id: i32, kind: i32, duration_ms: i32) -> rq::SetSceneTransition {
    let kind = usize::try_from(kind)
        .ok()
        .and_then(|i| TRANSITION_KINDS.items().get(i))
        .map(|&(k, _)| transition_kind(k));
    let duration_ms = u32::try_from(duration_ms).ok().map(|ms| ms.min(5_000));
    let transition = (kind.is_some() || duration_ms.is_some())
        .then_some(api::SceneTransition { kind, duration_ms });
    rq::SetSceneTransition {
        scene: id as u32,
        transition,
        kind_id: kind.map(|k| k.type_id().to_owned()),
    }
}

/// The `collection.set_transition` request that turns `old` into `new`.
fn transition_patch(
    old: &rbs_scene::CollectionTransition,
    new: &rbs_scene::CollectionTransition,
) -> rq::SetCollectionTransition {
    rq::SetCollectionTransition {
        kind: (old.kind != new.kind).then(|| transition_kind(new.kind)),
        direct_kind: (old.direct != new.direct).then(|| transition_kind(new.direct)),
        // A changed kind keeps its short name here: only a kind the user picks is
        // named by id (`kind_pick`), so a settings change keeps a missing kind.
        kind_id: None,
        direct_kind_id: None,
        fade: (old.fade != new.fade).then(|| api::FadeTransition {
            duration_ms: new.fade.duration_ms,
            easing: easing(new.fade.easing),
            via: new
                .fade
                .via
                .map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}")),
        }),
        swipe: (old.swipe != new.swipe).then(|| swipe(new.swipe)),
        slide: (old.slide != new.slide).then(|| swipe(new.slide)),
        stinger: (old.stinger != new.stinger).then(|| api::StingerTransition {
            source: new.stinger.source.map(|id| id.get()),
            cut_ms: new.stinger.cut_ms,
            cut_found_ms: None,
        }),
    }
}

fn transition_kind(k: rbs_scene::TransitionKind) -> api::TransitionKind {
    match k {
        rbs_scene::TransitionKind::Cut => api::TransitionKind::Cut,
        rbs_scene::TransitionKind::Fade => api::TransitionKind::Fade,
        rbs_scene::TransitionKind::Swipe => api::TransitionKind::Swipe,
        rbs_scene::TransitionKind::Slide => api::TransitionKind::Slide,
        rbs_scene::TransitionKind::Stinger => api::TransitionKind::Stinger,
        _ => api::TransitionKind::Move,
    }
}

fn easing(e: rbs_scene::GlideEasing) -> api::GlideEasing {
    match e {
        rbs_scene::GlideEasing::Linear => api::GlideEasing::Linear,
        _ => api::GlideEasing::EaseInOut,
    }
}

fn swipe(s: rbs_scene::SwipeSettings) -> api::SwipeTransition {
    api::SwipeTransition {
        duration_ms: s.duration_ms,
        easing: easing(s.easing),
        direction: match s.direction {
            rbs_scene::SwipeDirection::Right => api::SwipeDirection::Right,
            rbs_scene::SwipeDirection::Up => api::SwipeDirection::Up,
            rbs_scene::SwipeDirection::Down => api::SwipeDirection::Down,
            _ => api::SwipeDirection::Left,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transition_patch_carries_only_the_parts_that_changed() {
        let old = rbs_scene::CollectionTransition::default();
        let mut new = old;
        new.fade.via = Some([0x1a, 0x2b, 0x3c]);
        let p = transition_patch(&old, &new);
        assert_eq!(p.fade.and_then(|f| f.via).as_deref(), Some("#1a2b3c"));
        assert!(p.kind.is_none() && p.direct_kind.is_none() && p.swipe.is_none());
        assert!(p.slide.is_none() && p.stinger.is_none());
        assert_eq!(
            transition_patch(&old, &old),
            rq::SetCollectionTransition::default()
        );
    }

    #[test]
    fn a_picked_kind_is_named_by_id_so_it_replaces_a_missing_kind() {
        use rbs_scene::TransitionKind as K;
        // A missing kind loads as its Cut stand-in; picking Cut changes nothing in
        // the transition, yet the request names Cut by id (ADR-0221 decision 10).
        let old = rbs_scene::CollectionTransition {
            kind: K::Cut,
            direct: K::Cut,
            ..Default::default()
        };
        let p = kind_pick(&old, &old, Slot::Kind);
        assert_eq!(p.kind_id.as_deref(), Some("org.rbs.transition.cut"));
        assert!(p.kind.is_none() && p.direct_kind.is_none() && p.direct_kind_id.is_none());
        let mut fade = old;
        fade.direct = K::Fade;
        let p = kind_pick(&old, &fade, Slot::Direct);
        assert_eq!(p.direct_kind_id.as_deref(), Some("org.rbs.transition.fade"));
        assert!(p.direct_kind.is_none() && p.kind.is_none() && p.kind_id.is_none());
        // A settings change is not a pick: it keeps a missing kind.
        let mut slower = old;
        slower.fade.duration_ms += 100;
        let p = transition_patch(&old, &slower);
        assert!(p.kind_id.is_none() && p.direct_kind_id.is_none());
    }

    #[test]
    fn the_scene_card_names_its_kind_by_id_and_default_by_nothing() {
        let cut = scene_transition_request(4, 0, -1);
        assert_eq!(cut.kind_id.as_deref(), Some("org.rbs.transition.cut"));
        assert_eq!(
            cut.transition,
            Some(api::SceneTransition {
                kind: Some(api::TransitionKind::Cut),
                duration_ms: None
            })
        );
        let stinger = scene_transition_request(4, 5, -1);
        assert_eq!(
            stinger.kind_id.as_deref(),
            Some("org.rbs.transition.stinger")
        );
        // Default (the collection's kind) clears the override, which drops the id.
        let default = scene_transition_request(4, -1, -1);
        assert_eq!((default.transition, default.kind_id), (None, None));
        // Its own duration on the collection's kind names no kind.
        let own_ms = scene_transition_request(4, -1, 800);
        assert!(own_ms.kind_id.is_none());
        assert_eq!(own_ms.transition.and_then(|t| t.duration_ms), Some(800));
    }
}
