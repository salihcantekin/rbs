//! The scene collection: validated edits, each returning its own undo.

use crate::activity::{MAX_LINGER_S, SourceActivity};
use crate::model::MissingTransitions;
use std::collections::{BTreeMap, BTreeSet};

use rbs_core::media::Size;
use rbs_core::timing::FrameRate;
use rbs_graph::node::NodeTypeId;

mod copies;
mod error;
pub use error::SceneError;
mod buses;
mod canvas_ops;
mod companion;
mod field;
mod field_ops;
mod groups;
mod merge;
mod nesting;
mod ops;
mod scene_ops;
mod transitions;
mod validate;
pub use field::LevelEdits;
mod removal;
pub(crate) use validate::allowed_on;

pub use copies::{Duplicated, SourceCopy, SourceFields};
pub use removal::Removed;

use crate::arrange::{AutoItem, AutoLayout, auto_layout};
use crate::model::{
    AudioFrom, Canvas, CanvasId, CollectionGlide, CollectionTransition, DISPLAY_SOURCE_TYPE,
    DisplayChrome, Fallback, Filter, FilterId, Group, GroupId, GroupScroll, ItemContent, ItemId,
    Layout, MasterAudio, RecordSeparately, Scene, SceneAudio, SceneId, SceneItem, SceneLevel,
    SceneScope, SceneTransition, Sends, SettingValue, Settings, ShowStyle, Source, SourceAudio,
    SourceGlide, SourceId, SourceMonitor, SourceRegion, show_for_is_valid,
};
use nesting::{check_items, check_scene_items};

/// Legacy nesting limit, retained for source compatibility (ADR-0188).
pub const MAX_NESTING_DEPTH: usize = 16;

/// Largest canvas side, in pixels. Documents are shared and so untrusted; no GPU path
/// or encoder handles more.
pub const MAX_CANVAS_SIDE: u32 = 16_384;

/// Highest canvas frame rate, in frames per second.
pub const MAX_FRAME_RATE: u32 = 1000;

/// Most layers one scene may flatten to (counting hidden items, so showing an item
/// never fails). This is checked on every edit rather than left to the compositor.
pub const MAX_LAYERS: u64 = 4096;

/// An inverse edit. Applying it with [`SceneCollection::undo`] restores the state
/// before the edit and returns the record that redoes it. Records must be applied in
/// reverse order of the edits that produced them (a stack); out-of-order use is refused
/// with [`SceneError::UndoConflict`] or ordinary validation errors, never applied
/// half-way.
#[derive(Debug, Clone, PartialEq)]
pub struct Undo(Op);

impl Undo {
    /// The scenes this record would make Inactive when applied (ADR-0195), so the host
    /// can refuse an undo or redo that would take a scene off the air.
    pub fn deactivates(&self) -> Vec<SceneId> {
        fn walk(op: &Op, out: &mut Vec<SceneId>) {
            match op {
                Op::SetSceneActive {
                    scene, new: false, ..
                } => out.push(*scene),
                Op::Batch(ops) => ops.iter().for_each(|o| walk(o, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        walk(&self.0, &mut out);
        out
    }
}

/// One primitive, invertible change.
#[derive(Debug, Clone, PartialEq)]
enum Op {
    InsertCanvas {
        canvas: Canvas,
        overrides: Vec<(ItemId, Layout)>,
        group_scrolls: Vec<(SceneId, GroupId, GroupScroll)>,
        /// Its global scene, removed with it (ADR-0065).
        globals: Option<Scene>,
    },
    RemoveCanvas(CanvasId),
    /// Replaces only a canvas's master volume and mute (ADR-0081).
    SetCanvasMaster {
        canvas: CanvasId,
        expected: MasterAudio,
        new: MasterAudio,
    },
    /// Replaces a canvas only if it currently equals `expected`, so an undo used out
    /// of order is refused instead of reverting later changes. Everything but its
    /// `master`, which stays as it is (a live control with its own record).
    ReplaceCanvas {
        expected: Canvas,
        new: Canvas,
    },
    InsertSource {
        source: Source,
        placements: Vec<(SceneId, usize, SceneItem)>,
        /// Its entries in scenes' own levels (ADR-0091), put back into the scenes
        /// still in Own levels.
        levels: Vec<(SceneId, SceneLevel)>,
        /// Its send levels on each canvas (ADR-0097 decision 9).
        sends: Vec<(CanvasId, Sends)>,
    },
    RemoveSource(SourceId),
    /// A bus or send record (ADR-0097 decision 9, ADR-0170).
    Bus(buses::BusOp),
    /// Several edits that undo and redo as one (a picture deleted with its companions,
    /// ADR-0096). The inverse runs them in reverse order.
    Batch(Vec<Op>),
    /// Replaces everything of a source but its `audio`, which stays as it is.
    ReplaceSource {
        expected: Source,
        new: Source,
    },
    /// Replaces the live values of one filter (ADR-0202): a field edit that is not an
    /// undo step of the shared stack.
    SetFilterLive {
        source: SourceId,
        filter: FilterId,
        expected: Settings,
        new: Settings,
    },
    /// Replaces only a source's volume, mute and sync offset.
    SetSourceAudio {
        source: SourceId,
        expected: SourceAudio,
        new: SourceAudio,
    },
    /// Replaces the collection glide (ADR-0100).
    SetGlide {
        expected: CollectionGlide,
        new: CollectionGlide,
    },
    /// Replaces the collection transition (ADR-0128).
    SetTransition {
        expected: CollectionTransition,
        new: CollectionTransition,
    },
    /// Replaces the ids kept for the collection's missing transition kinds (ADR-0221).
    SetMissingTransitions {
        expected: MissingTransitions,
        new: MissingTransitions,
    },
    /// Replaces the id kept for a scene's missing transition kind (ADR-0221).
    SetSceneTransitionMissing {
        scene: SceneId,
        expected: Option<String>,
        new: Option<String>,
    },
    /// Replaces a scene's transition override (ADR-0135).
    SetSceneTransition {
        scene: SceneId,
        expected: Option<SceneTransition>,
        new: Option<SceneTransition>,
    },
    /// Replaces a scene's Active flag (ADR-0195).
    SetSceneActive {
        scene: SceneId,
        expected: bool,
        new: bool,
    },
    /// Replaces a source's optional glide override (ADR-0100).
    SetSourceGlide {
        source: SourceId,
        expected: Option<SourceGlide>,
        new: Option<SourceGlide>,
    },
    /// Replaces a source's region (ADR-0103). Not a settings change.
    SetSourceRegion {
        source: SourceId,
        expected: Option<SourceRegion>,
        new: Option<SourceRegion>,
    },
    /// Replaces which of a source's feeds are recorded separately (ADR-0086).
    SetSourceRecordSeparately {
        source: SourceId,
        expected: RecordSeparately,
        new: RecordSeparately,
    },
    /// Replaces a source's activity policy (ADR-0152).
    SetSourceActivity {
        source: SourceId,
        expected: SourceActivity,
        new: SourceActivity,
    },
    /// Replaces a display source's chrome and the region it writes (ADR-0104).
    SetSourceChrome {
        source: SourceId,
        expected_chrome: Option<DisplayChrome>,
        expected_region: Option<SourceRegion>,
        new_chrome: Option<DisplayChrome>,
        new_region: Option<SourceRegion>,
    },
    InsertScene {
        scene: Scene,
        placements: Vec<(SceneId, usize, SceneItem)>,
        shown: Vec<(CanvasId, bool, bool)>,
        /// Canvases whose global scene it was (ADR-0065).
        globals: Vec<CanvasId>,
    },
    RemoveScene(SceneId),
    /// Turns a scene's Own levels on (`new` is `Some`) or off (ADR-0091). Checks only
    /// the mode, so live level edits never make it conflict; the inverse keeps the
    /// entries current when it is applied.
    SetSceneAudio {
        scene: SceneId,
        expected_own: bool,
        new: Option<SceneAudio>,
    },
    /// Replaces one entry of a scene in Own levels (`None`: no entry, ADR-0091).
    SetSceneLevel {
        scene: SceneId,
        source: SourceId,
        expected: Option<SceneLevel>,
        new: Option<SceneLevel>,
    },
    /// Replaces a scene's group list (ADR-0182). The items' tags change in the same
    /// batch.
    SetGroups {
        scene: SceneId,
        expected: Vec<Group>,
        new: Vec<Group>,
    },
    ReplaceSceneHeader {
        id: SceneId,
        expected: (String, SceneScope),
        new: (String, SceneScope),
    },
    InsertItem {
        scene: SceneId,
        index: usize,
        item: SceneItem,
    },
    RemoveItem(ItemId),
    ReplaceItem {
        expected: SceneItem,
        new: SceneItem,
    },
    /// Several `ReplaceItem`s as one step (auto layout, ADR-0093).
    ReplaceItems(Vec<(SceneItem, SceneItem)>),
    /// Replaces every item of a scene at once, in order (ADR-0151): the program's
    /// items put back when studio mode ends.
    SetSceneItems {
        scene: SceneId,
        expected: Vec<SceneItem>,
        new: Vec<SceneItem>,
    },
    MoveItem {
        item: ItemId,
        from: usize,
        to: usize,
    },
}

/// Counters for ids; ids are never reused, so undo can restore an object under its old
/// id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct NextIds {
    canvas: u32,
    source: u32,
    scene: u32,
    item: u32,
    filter: u32,
    bus: u32,
    group: u32,
}

/// The next id of each kind a collection will issue: what a document stores so ids are
/// not reused after a reload ([`SceneCollection::id_counters`],
/// [`SceneCollection::from_parts`]).
///
/// Adding a kind of id adds a field, which is a breaking change for callers that build
/// it with a struct expression; that is intended, since a document then needs the new
/// counter too.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IdCounters {
    /// Next canvas id.
    pub canvas: u32,
    /// Next source id.
    pub source: u32,
    /// Next scene id.
    pub scene: u32,
    /// Next item id.
    pub item: u32,
    /// Next filter id.
    pub filter: u32,
    /// Next bus id (scene format 29, ADR-0170). 0 and 1 both issue 1: 0 is `main`.
    pub bus: u32,
    /// Next group id (ADR-0182). Always stored, with or without groups.
    pub group: u32,
}

fn issue(counter: &mut u32) -> Result<u32, SceneError> {
    let id = *counter;
    *counter = counter.checked_add(1).ok_or(SceneError::IdsExhausted)?;
    Ok(id)
}

/// A set of canvases, sources and scenes saved together (glossary: Scene collection).
///
/// Every edit validates the whole result before changing anything, so the collection
/// always satisfies the invariants in the scene model spec, and returns an [`Undo`].
///
/// Equality compares content (canvases, sources, scenes) and ignores the id counters,
/// which undo never winds back.
#[derive(Debug, Clone, Default)]
pub struct SceneCollection {
    canvases: BTreeMap<CanvasId, Canvas>,
    sources: BTreeMap<SourceId, Source>,
    scenes: BTreeMap<SceneId, Scene>,
    /// Which scene holds each item. Rebuilt with the scenes; not stored in the file.
    item_scene: BTreeMap<ItemId, SceneId>,
    /// Morph on a program-scene change (ADR-0100).
    glide: CollectionGlide,
    /// The transition a program change uses (ADR-0128).
    transition: CollectionTransition,
    /// The stored ids of its kinds that are not installed (ADR-0221).
    missing: MissingTransitions,
    next: NextIds,
    /// Bumped on every committed edit. Not saved. Compared by the control thread so
    /// an unchanged collection does not rebuild source rows.
    generation: u64,
    /// Level-only field edits ([`SceneCollection::level_edits`]). Not saved.
    level_edits: LevelEdits,
}

impl PartialEq for SceneCollection {
    fn eq(&self, other: &Self) -> bool {
        self.canvases == other.canvases
            && self.sources == other.sources
            && self.scenes == other.scenes
            && self.item_scene == other.item_scene
            && self.glide == other.glide
            && self.transition == other.transition
            && self.missing == other.missing
    }
}

fn check_name(name: &str) -> Result<(), SceneError> {
    if name.trim().is_empty() {
        Err(SceneError::EmptyName)
    } else {
        Ok(())
    }
}

fn check_type(type_id: &NodeTypeId) -> Result<(), SceneError> {
    if type_id.is_well_formed() {
        Ok(())
    } else {
        Err(SceneError::BadTypeId(type_id.clone()))
    }
}

fn check_settings(settings: &Settings) -> Result<(), SceneError> {
    for (key, value) in settings {
        if let SettingValue::Float(v) = value
            && !v.is_finite()
        {
            return Err(SceneError::InvalidSetting(key.clone()));
        }
    }
    Ok(())
}

impl SceneCollection {
    /// An empty collection.
    pub fn new() -> Self {
        Self::default()
    }

    /// A collection from its parts, as a document stores them: the validating loader.
    ///
    /// Names are trimmed like edits trim them. Ids must be unique per kind (items across
    /// every scene); the whole result must satisfy every invariant of the scene model
    /// spec, so a loaded collection is as valid as an edited one. A counter below an id
    /// in use is raised past the highest one, so a document with stale or missing
    /// counters never makes the collection reuse an id it holds.
    /// Like [`from_parts`](Self::from_parts) with the shipped default glide.
    pub fn from_parts(
        canvases: Vec<Canvas>,
        sources: Vec<Source>,
        scenes: Vec<Scene>,
        counters: IdCounters,
    ) -> Result<Self, SceneError> {
        Self::from_parts_with_glide(
            canvases,
            sources,
            scenes,
            counters,
            CollectionGlide::default(),
        )
    }

    /// A collection from its parts and a collection glide (ADR-0100).
    pub fn from_parts_with_glide(
        canvases: Vec<Canvas>,
        sources: Vec<Source>,
        scenes: Vec<Scene>,
        counters: IdCounters,
        glide: CollectionGlide,
    ) -> Result<Self, SceneError> {
        check_scene_items(&scenes)?;
        if !glide.is_valid() {
            return Err(SceneError::InvalidGlide);
        }
        for s in &sources {
            if s.glide.is_some_and(|g| !g.is_valid()) {
                return Err(SceneError::InvalidGlide);
            }
        }
        Self::from_parts_inner(canvases, sources, scenes, counters, glide)
    }

    /// A collection from its parts, its glide and its transition (ADR-0128): the
    /// loader of format 19.
    pub fn from_parts_with_transition(
        canvases: Vec<Canvas>,
        sources: Vec<Source>,
        scenes: Vec<Scene>,
        counters: IdCounters,
        glide: CollectionGlide,
        transition: CollectionTransition,
    ) -> Result<Self, SceneError> {
        check_scene_items(&scenes)?;
        if !transition.is_valid() {
            return Err(SceneError::InvalidTransition);
        }
        let mut col = Self::from_parts_with_glide(canvases, sources, scenes, counters, glide)?;
        col.transition = transition;
        if let Some(id) = transition.stinger.source {
            col.get_source(id)?;
        }
        Ok(col)
    }

    fn from_parts_inner(
        canvases: Vec<Canvas>,
        sources: Vec<Source>,
        scenes: Vec<Scene>,
        counters: IdCounters,
        glide: CollectionGlide,
    ) -> Result<Self, SceneError> {
        fn above(counter: u32, id: u32) -> Result<u32, SceneError> {
            Ok(counter.max(id.checked_add(1).ok_or(SceneError::IdsExhausted)?))
        }
        let mut next = NextIds {
            canvas: counters.canvas,
            source: counters.source,
            scene: counters.scene,
            item: counters.item,
            filter: counters.filter,
            bus: counters.bus,
            group: counters.group,
        };
        let mut col = SceneCollection::new();
        for mut c in canvases {
            c.name = c.name.trim().to_owned();
            next.canvas = above(next.canvas, c.id.0)?;
            (next.bus, next.filter) = buses::counters_above(&mut c, next.bus, next.filter)?;
            let id = c.id;
            if col.canvases.insert(id, c).is_some() {
                return Err(SceneError::DuplicateId(id.to_string()));
            }
        }
        for mut s in sources {
            s.name = s.name.trim().to_owned();
            next.source = above(next.source, s.id.0)?;
            for f in &s.filters {
                next.filter = above(next.filter, f.id.0)?;
            }
            let id = s.id;
            if col.sources.insert(id, s).is_some() {
                return Err(SceneError::DuplicateId(id.to_string()));
            }
        }
        let mut items = BTreeSet::new();
        for mut s in scenes {
            s.name = s.name.trim().to_owned();
            next.scene = above(next.scene, s.id.0)?;
            for g in &s.groups {
                next.group = above(next.group, g.id.0)?;
            }
            for i in &s.items {
                next.item = above(next.item, i.id.0)?;
                if !items.insert(i.id) {
                    return Err(SceneError::DuplicateId(i.id.to_string()));
                }
            }
            let id = s.id;
            for item in &s.items {
                col.item_scene.insert(item.id, id);
            }
            if col.scenes.insert(id, s).is_some() {
                return Err(SceneError::DuplicateId(id.to_string()));
            }
        }
        col.next = next;
        col.glide = glide;
        col.validate()?;
        Ok(col)
    }

    /// The next id of each kind this collection will issue.
    pub fn id_counters(&self) -> IdCounters {
        let n = &self.next;
        IdCounters {
            canvas: n.canvas,
            source: n.source,
            scene: n.scene,
            item: n.item,
            filter: n.filter,
            bus: n.bus,
            group: n.group,
        }
    }

    // ----- queries -----

    /// Canvases by id.
    pub fn canvases(&self) -> impl Iterator<Item = &Canvas> {
        self.canvases.values()
    }

    /// Sources by id.
    pub fn sources(&self) -> impl Iterator<Item = &Source> {
        self.sources.values()
    }

    /// Collection glide defaults (ADR-0100).
    pub fn glide(&self) -> CollectionGlide {
        self.glide
    }

    /// The transition a program change uses (ADR-0128).
    pub fn transition(&self) -> CollectionTransition {
        self.transition
    }

    /// Scenes by id.
    pub fn scenes(&self) -> impl Iterator<Item = &Scene> {
        self.scenes.values()
    }

    /// A canvas.
    pub fn canvas(&self, id: CanvasId) -> Option<&Canvas> {
        self.canvases.get(&id)
    }

    /// A source.
    pub fn source(&self, id: SourceId) -> Option<&Source> {
        self.sources.get(&id)
    }

    /// A scene.
    pub fn scene(&self, id: SceneId) -> Option<&Scene> {
        self.scenes.get(&id)
    }

    /// An item and the scene that holds it.
    pub fn item(&self, id: ItemId) -> Option<(SceneId, &SceneItem)> {
        let scene_id = *self.item_scene.get(&id)?;
        let scene = self.scenes.get(&scene_id)?;
        scene
            .items
            .iter()
            .find(|item| item.id == id)
            .map(|item| (scene_id, item))
    }

    /// Scenes canvas `canvas` may show: its own and shared ones (U15: the scene list
    /// shows which).
    pub fn scenes_for(&self, canvas: CanvasId) -> impl Iterator<Item = &Scene> {
        self.scenes.values().filter(move |s| match s.scope {
            SceneScope::Shared => true,
            SceneScope::Canvas(c) => c == canvas,
        })
    }

    /// `layout`, stored in `canvas`'s layout space, as drawn at the canvas's current
    /// size (ADR-0110). The layout itself when the canvas is missing or the sizes match.
    pub fn placed_layout(&self, canvas: CanvasId, layout: &Layout) -> Layout {
        match self.canvas(canvas) {
            Some(c) => layout.placed_in(
                (c.layout_size.width, c.layout_size.height),
                (c.size.width, c.size.height),
            ),
            None => *layout,
        }
    }

    /// The layout to store so `canvas` draws `live` (ADR-0110). `live` is in the
    /// canvas's current pixels. The layout itself when the canvas is missing or the
    /// sizes match.
    pub fn stored_layout(&self, canvas: CanvasId, live: &Layout) -> Layout {
        match self.canvas(canvas) {
            Some(c) => live.stored_in(
                (c.layout_size.width, c.layout_size.height),
                (c.size.width, c.size.height),
            ),
            None => *live,
        }
    }

    /// Items (scene, item) that place source `id`.
    pub fn placements_of(&self, id: SourceId) -> Vec<(SceneId, ItemId)> {
        self.items_where(|c| c == ItemContent::Source(id))
    }

    fn items_where(&self, pred: impl Fn(ItemContent) -> bool) -> Vec<(SceneId, ItemId)> {
        self.scenes
            .values()
            .flat_map(|s| {
                s.items
                    .iter()
                    .filter(|i| pred(i.content))
                    .map(move |i| (s.id, i.id))
            })
            .collect()
    }

    // ----- edits -----

    /// Adds a canvas.
    pub fn add_canvas(
        &mut self,
        name: &str,
        size: Size,
        frame_rate: FrameRate,
    ) -> Result<(CanvasId, Undo), SceneError> {
        let mut next = self.next.clone();
        let id = CanvasId(issue(&mut next.canvas)?);
        let canvas = Canvas {
            id,
            name: name.trim().to_owned(),
            size,
            layout_size: size,
            frame_rate,
            program: None,
            preview: None,
            globals: None,
            master: MasterAudio::default(),
            follow: None,
            fallback: Fallback::default(),
            audio_from: AudioFrom::default(),
            order: Vec::new(),
            buses: Vec::new(),
            sends: BTreeMap::new(),
        };
        let undo = self.apply_with(
            Op::InsertCanvas {
                canvas,
                overrides: Vec::new(),
                group_scrolls: Vec::new(),
                globals: None,
            },
            next,
        )?;
        Ok((id, undo))
    }

    /// Removes a canvas. Fails while scenes are scoped to it; per-canvas layouts for
    /// it are dropped (and restored by the undo).
    pub fn remove_canvas(&mut self, id: CanvasId) -> Result<Undo, SceneError> {
        self.apply(Op::RemoveCanvas(id))
    }

    /// Renames a canvas.
    pub fn rename_canvas(&mut self, id: CanvasId, name: &str) -> Result<Undo, SceneError> {
        let mut canvas = self.get_canvas(id)?.clone();
        canvas.name = name.trim().to_owned();
        self.replace_canvas(canvas)
    }

    /// Changes a canvas's size and frame rate. The layout space stays, and item
    /// layouts are not rewritten (ADR-0110): flattening fits them into the new size.
    pub fn set_canvas_format(
        &mut self,
        id: CanvasId,
        size: Size,
        frame_rate: FrameRate,
    ) -> Result<Undo, SceneError> {
        let mut canvas = self.get_canvas(id)?.clone();
        canvas.size = size;
        canvas.frame_rate = frame_rate;
        self.replace_canvas(canvas)
    }

    /// Makes `canvas` show the program scene of `follow` (ADR-0093), or its own with
    /// `None`. `InvalidFollow` when `follow` is the canvas itself, unknown, itself a
    /// follower, or followed by another canvas, or when a fallback scene cannot be shown
    /// on `canvas`.
    pub fn set_canvas_follow(
        &mut self,
        canvas: CanvasId,
        follow: Option<CanvasId>,
        fallback: Fallback,
    ) -> Result<Undo, SceneError> {
        let mut c = self.get_canvas(canvas)?.clone();
        c.follow = follow;
        c.fallback = fallback;
        self.replace_canvas(c)
    }

    /// The program scene each following canvas shows now (ADR-0093 decision 3): the
    /// followed canvas's program scene when the follower may show it, else its fallback
    /// (`Scene`, or `KeepLast`: the scene in `last`, then its own program scene). A
    /// follower with nothing to show is left out. `last` holds what each follower showed
    /// the previous time.
    pub fn followed_programs(
        &self,
        last: &BTreeMap<CanvasId, SceneId>,
    ) -> BTreeMap<CanvasId, SceneId> {
        let mut shown = BTreeMap::new();
        for c in self.canvases.values() {
            let Some(target) = c.follow.and_then(|f| self.canvases.get(&f)) else {
                continue;
            };
            let direct = target.program.filter(|s| {
                self.scenes
                    .get(s)
                    .is_some_and(|s| allowed_on(s.scope, c.id))
            });
            let scene = direct.or(match c.fallback {
                Fallback::Scene(s) => Some(s),
                Fallback::KeepLast => last
                    .get(&c.id)
                    .copied()
                    .filter(|s| self.scenes.contains_key(s))
                    .or(c.program),
            });
            if let Some(scene) = scene {
                shown.insert(c.id, scene);
            }
        }
        shown
    }

    /// Sets a canvas's master volume, a linear factor in `0.0..=1.0` (ADR-0081;
    /// `InvalidVolume` otherwise). A live control: the binder ignores it.
    pub fn set_canvas_master_volume(
        &mut self,
        id: CanvasId,
        volume: f32,
    ) -> Result<Undo, SceneError> {
        let expected = self.get_canvas(id)?.master;
        let new = MasterAudio { volume, ..expected };
        if !new.is_valid() {
            return Err(SceneError::InvalidVolume);
        }
        self.apply(Op::SetCanvasMaster {
            canvas: id,
            expected,
            new,
        })
    }

    /// Mutes or unmutes a canvas's master (ADR-0081); the volume is kept.
    pub fn set_canvas_master_muted(
        &mut self,
        id: CanvasId,
        muted: bool,
    ) -> Result<Undo, SceneError> {
        let expected = self.get_canvas(id)?.master;
        let new = MasterAudio { muted, ..expected };
        self.apply(Op::SetCanvasMaster {
            canvas: id,
            expected,
            new,
        })
    }

    /// Puts `scene` on air on `canvas` (`None`: nothing on air). A cut; transitions
    /// are run by the engine between the old and new program.
    pub fn set_program(
        &mut self,
        canvas: CanvasId,
        scene: Option<SceneId>,
    ) -> Result<Undo, SceneError> {
        let mut c = self.get_canvas(canvas)?.clone();
        c.program = scene;
        self.replace_canvas(c)
    }

    /// Sets the preview scene of `canvas` (`None` turns studio mode off).
    pub fn set_preview(
        &mut self,
        canvas: CanvasId,
        scene: Option<SceneId>,
    ) -> Result<Undo, SceneError> {
        let mut c = self.get_canvas(canvas)?.clone();
        c.preview = scene;
        self.replace_canvas(c)
    }

    /// Makes `scene` the global scene of `canvas` (ADR-0065), or clears it with
    /// `None`. The scene must be scoped to that canvas, shown nowhere, nested nowhere
    /// and hold only sources (`GlobalScene`).
    pub fn set_globals(
        &mut self,
        canvas: CanvasId,
        scene: Option<SceneId>,
    ) -> Result<Undo, SceneError> {
        let mut c = self.get_canvas(canvas)?.clone();
        c.globals = scene;
        self.replace_canvas(c)
    }

    /// The scenes `canvas` may show as program or preview, in the canvas's scene list
    /// order: those `scenes_for` gives, without global scenes (ADR-0065). An empty
    /// `order` (a document from before format 11) is id order. Scene lists, switching
    /// and program fallbacks use this; code that must reach every item of the canvas
    /// (a rescale) uses `scenes_for`.
    pub fn showable_scenes(&self, canvas: CanvasId) -> Vec<&Scene> {
        let globals = self.globals_of(canvas);
        let mut list: Vec<&Scene> = self
            .scenes_for(canvas)
            .filter(|s| Some(s.id) != globals)
            .collect();
        let order = self
            .canvases
            .get(&canvas)
            .map(|c| c.order.as_slice())
            .unwrap_or(&[]);
        if !order.is_empty() {
            // Unknown ids (a scene added after the order was saved) stay at the end,
            // in id order. `sort_by_key` is stable. The first place of a repeated id
            // wins, as a scan from the front would.
            let mut rank = BTreeMap::new();
            for (index, id) in order.iter().enumerate() {
                rank.entry(*id).or_insert(index);
            }
            list.sort_by_key(|s| rank.get(&s.id).copied().unwrap_or(usize::MAX));
        }
        list
    }

    /// The showable scenes' ids, in list order.
    fn scene_order(&self, canvas: CanvasId) -> Result<Vec<SceneId>, SceneError> {
        let _ = self.get_canvas(canvas)?;
        Ok(self.showable_scenes(canvas).iter().map(|s| s.id).collect())
    }

    /// Writes the scene list order. Undo restores the previous canvas, including an
    /// empty order.
    fn set_scene_order(
        &mut self,
        canvas: CanvasId,
        order: Vec<SceneId>,
    ) -> Result<Undo, SceneError> {
        let mut c = self.get_canvas(canvas)?.clone();
        c.order = order;
        self.replace_canvas(c)
    }

    /// Moves `scene` one place up (`up`) or down in the canvas's scene list.
    /// `Ok(None)` when it is already at that end, or it is not in the list.
    pub fn move_scene(
        &mut self,
        canvas: CanvasId,
        scene: SceneId,
        up: bool,
    ) -> Result<Option<Undo>, SceneError> {
        let mut ids = self.scene_order(canvas)?;
        let Some(i) = ids.iter().position(|id| *id == scene) else {
            return Ok(None);
        };
        let j = if up {
            i.checked_sub(1)
        } else if i + 1 < ids.len() {
            Some(i + 1)
        } else {
            None
        };
        let Some(j) = j else {
            return Ok(None);
        };
        ids.swap(i, j);
        self.set_scene_order(canvas, ids).map(Some)
    }

    /// Moves `scene` to the start (`front`) or end of the canvas's scene list.
    /// `Ok(None)` when it is already there, or it is not in the list.
    pub fn move_scene_to_end(
        &mut self,
        canvas: CanvasId,
        scene: SceneId,
        front: bool,
    ) -> Result<Option<Undo>, SceneError> {
        let mut ids = self.scene_order(canvas)?;
        let Some(i) = ids.iter().position(|id| *id == scene) else {
            return Ok(None);
        };
        let dest = if front {
            0
        } else {
            ids.len().saturating_sub(1)
        };
        if i == dest {
            return Ok(None);
        }
        let id = ids.remove(i);
        ids.insert(dest, id);
        self.set_scene_order(canvas, ids).map(Some)
    }

    /// Moves `scene` to the place `to` has in the canvas's scene list (a row dragged
    /// onto another). `Ok(None)` when either scene is missing or they are the same.
    pub fn move_scene_to(
        &mut self,
        canvas: CanvasId,
        scene: SceneId,
        to: SceneId,
    ) -> Result<Option<Undo>, SceneError> {
        if scene == to {
            return Ok(None);
        }
        let mut ids = self.scene_order(canvas)?;
        let Some(from) = ids.iter().position(|id| *id == scene) else {
            return Ok(None);
        };
        let Some(index) = ids.iter().position(|id| *id == to) else {
            return Ok(None);
        };
        let id = ids.remove(from);
        // After the removal, inserting at the target's old index puts `scene` where
        // `to` was when `scene` was above it, and in front of `to` when it was below.
        let index = index.min(ids.len());
        ids.insert(index, id);
        self.set_scene_order(canvas, ids).map(Some)
    }

    /// The global scene of `canvas`, if it has one (ADR-0065).
    pub fn globals_of(&self, canvas: CanvasId) -> Option<SceneId> {
        self.canvases.get(&canvas).and_then(|c| c.globals)
    }

    /// True when `scene` is the global scene of some canvas.
    pub fn is_global_scene(&self, scene: SceneId) -> bool {
        self.canvases.values().any(|c| c.globals == Some(scene))
    }

    /// Adds a source that is not yet placed in any scene.
    pub fn add_source(
        &mut self,
        name: &str,
        type_id: NodeTypeId,
        settings: Settings,
    ) -> Result<(SourceId, Undo), SceneError> {
        let mut next = self.next.clone();
        let id = SourceId(issue(&mut next.source)?);
        let source = Source {
            id,
            name: name.trim().to_owned(),
            type_id,
            settings,
            filters: Vec::new(),
            audio: SourceAudio::default(),
            glide: None,
            hints: Default::default(),
            region: None,
            chrome: None,
            record_separately: RecordSeparately::default(),
            activity: SourceActivity::default(),
        };
        let undo = self.apply_with(
            Op::InsertSource {
                source,
                placements: Vec::new(),
                levels: Vec::new(),
                sends: Vec::new(),
            },
            next,
        )?;
        Ok((id, undo))
    }

    /// Renames a source.
    pub fn rename_source(&mut self, id: SourceId, name: &str) -> Result<Undo, SceneError> {
        let mut source = self.get_source(id)?.clone();
        source.name = name.trim().to_owned();
        self.replace_source(source, None)
    }

    /// Replaces a source's settings.
    pub fn set_source_settings(
        &mut self,
        id: SourceId,
        settings: Settings,
    ) -> Result<Undo, SceneError> {
        let mut source = self.get_source(id)?.clone();
        source.settings = settings;
        self.replace_source(source, None)
    }

    /// Changes a text source's settings and the default layout of one of its items as
    /// one undo step (a crisp resize, ADR-0129 decision 12): an `Op::Batch` of a
    /// `ReplaceSource` and a `ReplaceItem`. The item must place `source`.
    pub fn resize_text(
        &mut self,
        item: ItemId,
        settings: Settings,
        layout: Layout,
    ) -> Result<Undo, SceneError> {
        let old_item = self.get_item(item)?.clone();
        let ItemContent::Source(id) = old_item.content else {
            return Err(SceneError::UnknownItem(item));
        };
        let old_source = self.get_source(id)?.clone();
        let mut new_source = old_source.clone();
        new_source.settings = settings;
        let mut new_item = old_item.clone();
        new_item.layout = layout;
        self.apply(Op::Batch(vec![
            Op::ReplaceSource {
                expected: old_source,
                new: new_source,
            },
            Op::ReplaceItem {
                expected: old_item,
                new: new_item,
            },
        ]))
    }

    /// Replaces a source's settings and its hints in one step (a re-pick: undo restores
    /// both). The binder compares settings only, so hints alone never restart a source.
    pub fn set_source_settings_and_hints(
        &mut self,
        id: SourceId,
        settings: Settings,
        hints: std::collections::BTreeMap<String, String>,
    ) -> Result<Undo, SceneError> {
        let mut source = self.get_source(id)?.clone();
        source.settings = settings;
        source.hints = hints;
        self.replace_source(source, None)
    }

    /// Sets one live value of a filter (ADR-0202). Not for the shared undo stack: the
    /// caller drops the record. The binder sees the merged settings change and sends
    /// them to the node; a key that is not a live toggle of the type is the caller's
    /// to refuse (the scene model knows no schema).
    pub fn set_filter_live(
        &mut self,
        source: SourceId,
        filter: FilterId,
        key: &str,
        value: bool,
    ) -> Result<Undo, SceneError> {
        let expected = self
            .get_source(source)?
            .filters
            .iter()
            .find(|f| f.id == filter)
            .ok_or(SceneError::UnknownFilter(filter))?
            .live
            .clone();
        let mut new = expected.clone();
        new.insert(key.to_owned(), SettingValue::Bool(value));
        self.apply(Op::SetFilterLive {
            source,
            filter,
            expected,
            new,
        })
    }

    /// The live value of a filter's toggle, if one was ever set.
    pub fn filter_live(&self, source: SourceId, filter: FilterId, key: &str) -> Option<bool> {
        let f = self
            .sources
            .get(&source)?
            .filters
            .iter()
            .find(|f| f.id == filter)?;
        match f.live.get(key)? {
            SettingValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Sets a source's volume, a linear factor in `0.0..=1.0` (ADR-0059; `InvalidVolume`
    /// otherwise). The binder ignores it: the source keeps its node.
    pub fn set_source_volume(&mut self, id: SourceId, volume: f32) -> Result<Undo, SceneError> {
        let expected = self.get_source(id)?.audio;
        let new = SourceAudio { volume, ..expected };
        self.apply(Op::SetSourceAudio {
            source: id,
            expected,
            new,
        })
    }

    /// Mutes or unmutes a source's sound (ADR-0059); the volume is kept.
    pub fn set_source_muted(&mut self, id: SourceId, muted: bool) -> Result<Undo, SceneError> {
        let expected = self.get_source(id)?.audio;
        let new = SourceAudio { muted, ..expected };
        self.apply(Op::SetSourceAudio {
            source: id,
            expected,
            new,
        })
    }

    /// Sets whether a source is heard on the monitor output (ADR-0097 decision 5). A live
    /// control like the mute: the binder ignores it and the application sends it to the
    /// source's mixer strip.
    pub fn set_source_monitor(
        &mut self,
        id: SourceId,
        monitor: SourceMonitor,
    ) -> Result<Undo, SceneError> {
        let expected = self.get_source(id)?.audio;
        let new = SourceAudio {
            monitor,
            ..expected
        };
        self.apply(Op::SetSourceAudio {
            source: id,
            expected,
            new,
        })
    }

    /// Hides a source from the Mixer or shows it again (ADR-0080). A view choice like the
    /// mute: the sound and the volume are untouched and the binder ignores it.
    pub fn set_source_mixer_hidden(
        &mut self,
        id: SourceId,
        mixer_hidden: bool,
    ) -> Result<Undo, SceneError> {
        let expected = self.get_source(id)?.audio;
        let new = SourceAudio {
            mixer_hidden,
            ..expected
        };
        self.apply(Op::SetSourceAudio {
            source: id,
            expected,
            new,
        })
    }

    /// Sets the sync offset of a source's sound in milliseconds (ADR-0062;
    /// `InvalidSyncOffset` outside `-MAX_SYNC_OFFSET_MS..=MAX_SYNC_OFFSET_MS`). A live
    /// control like the volume: the binder ignores it.
    pub fn set_source_sync_offset(
        &mut self,
        id: SourceId,
        sync_offset_ms: i32,
    ) -> Result<Undo, SceneError> {
        let expected = self.get_source(id)?.audio;
        let new = expected.with_sync_offset(sync_offset_ms);
        self.apply(Op::SetSourceAudio {
            source: id,
            expected,
            new,
        })
    }

    /// Replaces the collection glide (ADR-0100; `InvalidGlide` when out of range).
    pub fn set_glide(&mut self, glide: CollectionGlide) -> Result<Undo, SceneError> {
        if !glide.is_valid() {
            return Err(SceneError::InvalidGlide);
        }
        let expected = self.glide;
        self.apply(Op::SetGlide {
            expected,
            new: glide,
        })
    }

    /// Makes a scene Active or Inactive (ADR-0195; one undo step). The caller refuses
    /// a scene that is on air or about to be; this only edits the flag.
    pub fn set_scene_active(&mut self, id: SceneId, active: bool) -> Result<Undo, SceneError> {
        let expected = self.get_scene(id)?.active;
        self.apply(Op::SetSceneActive {
            scene: id,
            expected,
            new: active,
        })
    }

    /// The active showable scene `step` places (1 or -1) from `anchor` in `canvas`'s
    /// list order, wrapping (ADR-0195). An inactive or absent anchor goes to the
    /// nearest active scene after (or before) its place; `NoOtherActiveScene` when
    /// there is none other than the anchor.
    pub fn next_active(
        &self,
        canvas: CanvasId,
        anchor: Option<SceneId>,
        step: i32,
    ) -> Result<SceneId, SceneError> {
        let list = self.showable_scenes(canvas);
        let n = list.len();
        let at = anchor.and_then(|a| list.iter().position(|s| s.id == a));
        let forward = step >= 0;
        for k in 1..=n {
            let index = match (at, forward) {
                (Some(i), true) => (i + k) % n,
                (Some(i), false) => (i + n - k % n) % n,
                (None, true) => k - 1,
                (None, false) => n - k,
            };
            let scene = list[index];
            if scene.active && Some(scene.id) != anchor {
                return Ok(scene.id);
            }
        }
        Err(SceneError::NoOtherActiveScene)
    }

    /// The scene in slot `n` (1-based) of `canvas`'s full list; `SceneInactive` when
    /// it is inactive (ADR-0195).
    pub fn scene_at_slot(&self, canvas: CanvasId, n: usize) -> Result<SceneId, SceneError> {
        let scene = n
            .checked_sub(1)
            .and_then(|i| self.showable_scenes(canvas).get(i).map(|s| s.id))
            .ok_or(SceneError::NoOtherActiveScene)?;
        if self.get_scene(scene)?.active {
            Ok(scene)
        } else {
            Err(SceneError::SceneInactive(scene))
        }
    }

    /// Sets or clears a source's slide override (ADR-0100; `InvalidGlide` when out of
    /// range). `None` clears it so the collection glide applies.
    pub fn set_source_glide(
        &mut self,
        id: SourceId,
        glide: Option<SourceGlide>,
    ) -> Result<Undo, SceneError> {
        if glide.is_some_and(|g| !g.is_valid()) {
            return Err(SceneError::InvalidGlide);
        }
        let expected = self.get_source(id)?.glide;
        self.apply(Op::SetSourceGlide {
            source: id,
            expected,
            new: glide,
        })
    }

    /// Sets which of a source's feeds are recorded as their own files (ADR-0086).
    /// One undo step. Both false is the default. The binder does not read it.
    pub fn set_source_record_separately(
        &mut self,
        id: SourceId,
        record_separately: RecordSeparately,
    ) -> Result<Undo, SceneError> {
        let expected = self.get_source(id)?.record_separately;
        self.apply(Op::SetSourceRecordSeparately {
            source: id,
            expected,
            new: record_separately,
        })
    }

    /// Sets a source's activity policy (ADR-0152). One undo step. Keys left `None`
    /// are the type's default. The collection does not know the type's traits: the
    /// host checks the values before it calls this, and the binder ignores a policy
    /// the type does not allow (`BindProblem::ActivityUnsupported`). A linger over
    /// [`MAX_LINGER_S`] is refused here.
    pub fn set_source_activity(
        &mut self,
        id: SourceId,
        activity: SourceActivity,
    ) -> Result<Undo, SceneError> {
        if activity.linger_s.is_some_and(|s| s > MAX_LINGER_S) {
            return Err(SceneError::InvalidActivity);
        }
        let expected = self.get_source(id)?.activity;
        self.apply(Op::SetSourceActivity {
            source: id,
            expected,
            new: activity,
        })
    }

    /// Sets or clears a source's region (ADR-0103). One undo step. The binder does
    /// not see it, so the capture node stays. `None` is the whole picture.
    pub fn set_source_region(
        &mut self,
        id: SourceId,
        region: Option<SourceRegion>,
    ) -> Result<Undo, SceneError> {
        let expected = self.get_source(id)?.region;
        self.apply(Op::SetSourceRegion {
            source: id,
            expected,
            new: region,
        })
    }

    /// Writes display chrome and the region those insets describe (ADR-0104).
    ///
    /// `None` clears chrome and the region together. Refused for any type other
    /// than [`DISPLAY_SOURCE_TYPE`]. Does not move scene items.
    pub fn set_display_chrome(
        &mut self,
        id: SourceId,
        chrome: Option<DisplayChrome>,
    ) -> Result<Undo, SceneError> {
        let source = self.get_source(id)?;
        if source.type_id.as_str() != DISPLAY_SOURCE_TYPE {
            return Err(SceneError::ChromeNotDisplay);
        }
        let expected_chrome = source.chrome;
        let expected_region = source.region;
        let new_region = chrome.map(DisplayChrome::region);
        self.apply(Op::SetSourceChrome {
            source: id,
            expected_chrome,
            expected_region,
            new_chrome: chrome,
            new_region,
        })
    }

    /// Replaces a filter's settings (ADR-0062). The model stores what it is given;
    /// callers check them against the filter type first.
    pub fn set_filter_settings(
        &mut self,
        source: SourceId,
        id: FilterId,
        settings: Settings,
    ) -> Result<Undo, SceneError> {
        let mut s = self.get_source(source)?.clone();
        let index = Self::filter_index(&s, id)?;
        s.filters[index].settings = settings;
        self.replace_source(s, None)
    }

    /// Adds a filter at the end of a source's chain.
    pub fn add_filter(
        &mut self,
        source: SourceId,
        type_id: NodeTypeId,
        settings: Settings,
    ) -> Result<(FilterId, Undo), SceneError> {
        let mut next = self.next.clone();
        let id = FilterId(issue(&mut next.filter)?);
        let mut s = self.get_source(source)?.clone();
        s.filters.push(Filter::new(id, type_id, settings));
        let undo = self.replace_source(s, Some(next))?;
        Ok((id, undo))
    }

    /// Removes a filter.
    pub fn remove_filter(&mut self, source: SourceId, id: FilterId) -> Result<Undo, SceneError> {
        let mut s = self.get_source(source)?.clone();
        let index = Self::filter_index(&s, id)?;
        s.filters.remove(index);
        self.replace_source(s, None)
    }

    /// Enables or disables a filter.
    pub fn set_filter_enabled(
        &mut self,
        source: SourceId,
        id: FilterId,
        enabled: bool,
    ) -> Result<Undo, SceneError> {
        let mut s = self.get_source(source)?.clone();
        let index = Self::filter_index(&s, id)?;
        s.filters[index].enabled = enabled;
        self.replace_source(s, None)
    }

    /// Moves a filter to position `index` in the chain.
    pub fn move_filter(
        &mut self,
        source: SourceId,
        id: FilterId,
        index: usize,
    ) -> Result<Undo, SceneError> {
        let mut s = self.get_source(source)?.clone();
        let from = Self::filter_index(&s, id)?;
        if index >= s.filters.len() {
            return Err(SceneError::IndexOutOfRange(index));
        }
        let filter = s.filters.remove(from);
        s.filters.insert(index, filter);
        self.replace_source(s, None)
    }

    /// Adds an empty scene.
    pub fn add_scene(
        &mut self,
        name: &str,
        scope: SceneScope,
    ) -> Result<(SceneId, Undo), SceneError> {
        let mut next = self.next.clone();
        let id = SceneId(issue(&mut next.scene)?);
        let scene = Scene {
            id,
            name: name.trim().to_owned(),
            scope,
            items: Vec::new(),
            audio: None,
            transition_in: None,
            transition_in_missing: None,
            groups: Vec::new(),
            active: true,
        };
        let undo = self.apply_with(
            Op::InsertScene {
                scene,
                placements: Vec::new(),
                shown: Vec::new(),
                globals: Vec::new(),
            },
            next,
        )?;
        Ok((id, undo))
    }

    /// Removes a scene. Items that nest it in other scenes are removed, and canvases
    /// showing it show nothing; the undo restores all of it.
    pub fn remove_scene(&mut self, id: SceneId) -> Result<Undo, SceneError> {
        self.apply(Op::RemoveScene(id))
    }

    /// Every source `scene` places on `canvas`: its own items, the items of scenes it
    /// nests and the canvas's global sources (ADR-0065), hidden items included. The
    /// sources [`SceneCollection::set_scene_own_levels`] callers copy.
    pub fn placed_sources(&self, canvas: CanvasId, scene: SceneId) -> BTreeSet<SourceId> {
        let mut found = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let globals = self.canvases.get(&canvas).and_then(|c| c.globals);
        let mut stack: Vec<SceneId> = globals.into_iter().chain([scene]).collect();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(s) = self.scenes.get(&id) else {
                continue;
            };
            for item in &s.items {
                match item.content {
                    ItemContent::Source(src) => {
                        found.insert(src);
                    }
                    ItemContent::Scene(nested) => stack.push(nested),
                }
            }
        }
        found
    }

    /// What is on air while any output of the studio runs (ADR-0052 decision 4): for
    /// every canvas, its program scene and, for a canvas that follows another, the
    /// followed canvas's program scene too (a superset of what it shows), then
    /// everything reachable from them: nested scenes, the canvas's global sources and
    /// every source they place, hidden items included. A source placed both here and
    /// in another scene counts, since editing it changes the picture on air.
    pub fn on_air(&self) -> OnAir {
        let mut on_air = OnAir::default();
        let mut stack: Vec<SceneId> = Vec::new();
        for c in self.canvases.values() {
            stack.extend(c.globals);
            stack.extend(c.program);
            if let Some(target) = c.follow.and_then(|f| self.canvases.get(&f)) {
                stack.extend(target.program);
            }
            if let Fallback::Scene(s) = c.fallback {
                stack.push(s);
            }
        }
        while let Some(id) = stack.pop() {
            if !on_air.scenes.insert(id) {
                continue;
            }
            let Some(s) = self.scenes.get(&id) else {
                continue;
            };
            for item in &s.items {
                on_air.items.insert(item.id);
                match item.content {
                    ItemContent::Source(src) => {
                        on_air.sources.insert(src);
                    }
                    ItemContent::Scene(nested) => stack.push(nested),
                }
            }
        }
        on_air
    }

    /// The levels a scene starts Own levels with (ADR-0091 decision 5): for every
    /// source it places on `canvas`, the level the scene makes heard in Shared levels,
    /// the source's own, so turning Own levels on changes nothing heard, on air or the
    /// next time the scene goes on air.
    pub fn heard_levels(&self, canvas: CanvasId, scene: SceneId) -> SceneAudio {
        let levels = self
            .placed_sources(canvas, scene)
            .into_iter()
            .filter_map(|id| {
                let audio = self.sources.get(&id)?.audio;
                Some((id, SceneLevel::new(Some(audio.volume), Some(audio.muted))))
            })
            .collect();
        SceneAudio::new(levels)
    }

    /// The program scene's own levels on `canvas`, while it is in Own levels
    /// (ADR-0091).
    pub fn program_levels(&self, canvas: CanvasId) -> Option<&SceneAudio> {
        let program = self.canvases.get(&canvas)?.program?;
        self.scenes.get(&program)?.audio.as_ref()
    }

    /// The volume and mute the mixer of `canvas` gives `source` (ADR-0091 decision 3):
    /// the program scene's entry over the source's own values. `None` for an unknown
    /// source.
    pub fn heard_audio(&self, canvas: CanvasId, source: SourceId) -> Option<SourceAudio> {
        let audio = self.sources.get(&source)?.audio;
        Some(match self.program_levels(canvas) {
            Some(levels) => levels.heard(source, audio),
            None => audio,
        })
    }

    /// Renames a scene.
    pub fn rename_scene(&mut self, id: SceneId, name: &str) -> Result<Undo, SceneError> {
        let scene = self.get_scene(id)?;
        let expected = (scene.name.clone(), scene.scope);
        let new = (name.trim().to_owned(), scene.scope);
        self.apply(Op::ReplaceSceneHeader { id, expected, new })
    }

    /// Changes which canvases may show a scene. Refused if a canvas showing it would
    /// no longer be allowed to.
    pub fn set_scene_scope(&mut self, id: SceneId, scope: SceneScope) -> Result<Undo, SceneError> {
        let scene = self.get_scene(id)?;
        let expected = (scene.name.clone(), scene.scope);
        let new = (scene.name.clone(), scope);
        self.apply(Op::ReplaceSceneHeader { id, expected, new })
    }

    /// Places a source in `scene` at `index` (0 is the bottom; `None` puts it on top).
    /// A scene placement is refused with [`SceneError::NestingUnsupported`].
    pub fn add_item(
        &mut self,
        scene: SceneId,
        content: ItemContent,
        layout: Layout,
        index: Option<usize>,
    ) -> Result<(ItemId, Undo), SceneError> {
        if matches!(content, ItemContent::Scene(_)) {
            return Err(SceneError::NestingUnsupported);
        }
        let mut next = self.next.clone();
        let id = ItemId(issue(&mut next.item)?);
        let items = &self.get_scene(scene)?.items;
        let index = match index {
            Some(i) => groups::above_block(items, i),
            None => items.len(),
        };
        let item = SceneItem {
            id,
            content,
            visible: true,
            show_for_ms: None,
            show_style: None,
            locked: false,
            layout,
            overrides: BTreeMap::new(),
            group: None,
        };
        let undo = self.apply_with(Op::InsertItem { scene, index, item }, next)?;
        Ok((id, undo))
    }

    /// Removes an item from its scene only (glossary: Remove from scene).
    pub fn remove_item(&mut self, id: ItemId) -> Result<Undo, SceneError> {
        self.apply(Op::RemoveItem(id))
    }

    /// Moves an item to position `index` in its scene (0 is the bottom).
    pub fn move_item(&mut self, id: ItemId, index: usize) -> Result<Undo, SceneError> {
        let (scene, _) = self.item(id).ok_or(SceneError::UnknownItem(id))?;
        let from = self
            .get_scene(scene)?
            .items
            .iter()
            .position(|i| i.id == id)
            .ok_or(SceneError::UnknownItem(id))?;
        self.apply(Op::MoveItem {
            item: id,
            from,
            to: index,
        })
    }

    /// Shows or hides an item. The lasting eye; a timed-show cue is host session
    /// state and is not written here (ADR-0105).
    pub fn set_item_visible(&mut self, id: ItemId, visible: bool) -> Result<Undo, SceneError> {
        let mut item = self.get_item(id)?.clone();
        item.visible = visible;
        self.replace_item(item)
    }

    /// Sets how long Show draws a hidden item, or clears it (`None`). One undo step.
    /// `InvalidShowFor` when the duration is outside `1..=MAX_SHOW_FOR_MS` (ADR-0105).
    pub fn set_item_show_for(
        &mut self,
        id: ItemId,
        show_for_ms: Option<u32>,
    ) -> Result<Undo, SceneError> {
        if !show_for_is_valid(show_for_ms) {
            return Err(SceneError::InvalidShowFor);
        }
        let mut item = self.get_item(id)?.clone();
        first_show_for_style(&mut item, show_for_ms);
        item.show_for_ms = show_for_ms;
        self.replace_item(item)
    }

    /// Sets how an item appears and disappears for timed show and the eye, or clears
    /// it (`None`: cut in and out). One undo step. `InvalidShowStyle` when a duration is
    /// above `MAX_GLIDE_MS`, a type id is blank or too long, or a member of a group with
    /// group Scroll would slide or zoom (ADR-0252 decisions 1 and 2).
    pub fn set_item_show_style(
        &mut self,
        id: ItemId,
        show_style: Option<ShowStyle>,
    ) -> Result<Undo, SceneError> {
        if show_style.as_ref().is_some_and(|s| !s.is_valid()) {
            return Err(SceneError::InvalidShowStyle);
        }
        let mut item = self.get_item(id)?.clone();
        item.show_style = show_style;
        self.replace_item(item)
    }

    /// Locks or unlocks an item (ADR-0059): a locked item cannot be changed with the
    /// pointer on the picture panel. Nothing here refuses edits of locked items.
    pub fn set_item_locked(&mut self, id: ItemId, locked: bool) -> Result<Undo, SceneError> {
        let mut item = self.get_item(id)?.clone();
        item.locked = locked;
        self.replace_item(item)
    }

    /// Sets an item's layout: the default (`canvas` is `None`) or the one for one
    /// canvas (U15: independent layout per canvas).
    pub fn set_item_layout(
        &mut self,
        id: ItemId,
        canvas: Option<CanvasId>,
        layout: Layout,
    ) -> Result<Undo, SceneError> {
        let mut item = self.get_item(id)?.clone();
        match canvas {
            None => item.layout = layout,
            Some(c) => {
                self.get_canvas(c)?;
                item.overrides.insert(c, layout);
            }
        }
        self.replace_item(item)
    }

    /// Arranges the visible source items of `scene` for `canvas` (ADR-0093 decision 4):
    /// each item gets a layout of its own for that canvas, in one undo step. `picture`
    /// gives the size of a source's uncropped picture (`None`: the item keeps its
    /// layout); `focus` the cut point of an item (`0.0` to `1.0`, default the centre).
    /// Nested scenes and hidden items are left alone.
    pub fn auto_layout(
        &mut self,
        canvas: CanvasId,
        scene: SceneId,
        mode: AutoLayout,
        picture: &dyn Fn(SourceId) -> Option<(u32, u32)>,
        focus: &BTreeMap<ItemId, f32>,
    ) -> Result<Undo, SceneError> {
        let target = self.get_canvas(canvas)?;
        let space = (target.layout_size.width, target.layout_size.height);
        let size = (target.size.width, target.size.height);
        let s = self.get_scene(scene)?;
        let mut chosen: Vec<(&SceneItem, (u32, u32))> = Vec::new();
        for item in &s.items {
            if let (true, ItemContent::Source(src)) = (item.visible, item.content)
                && let Some(p) = picture(src)
            {
                chosen.push((item, p));
            }
        }
        let inputs: Vec<AutoItem> = chosen
            .iter()
            .map(|(item, p)| AutoItem {
                layout: item
                    .overrides
                    .get(&canvas)
                    .copied()
                    .unwrap_or(item.layout)
                    .placed_in(space, size),
                picture: *p,
                focus: focus.get(&item.id).copied().unwrap_or(0.5),
            })
            .collect();
        let layouts = auto_layout(mode, size, &inputs);
        let mut pairs = Vec::new();
        for ((item, _), layout) in chosen.iter().zip(layouts) {
            let Some(layout) = layout else { continue };
            let mut new = (*item).clone();
            new.overrides.insert(canvas, layout.stored_in(space, size));
            pairs.push(((*item).clone(), new));
        }
        self.apply(Op::ReplaceItems(pairs))
    }

    /// Replaces every item of `scene`, in order (bottom first), as one undo step
    /// (ADR-0151). Items keep their ids: one not in the scene now must have been
    /// issued by this collection and be free (an item removed earlier). The
    /// collection's invariants hold as for any edit.
    pub fn set_scene_items(
        &mut self,
        scene: SceneId,
        items: Vec<SceneItem>,
    ) -> Result<Undo, SceneError> {
        check_items(&items)?;
        let expected = self.get_scene(scene)?.items.clone();
        self.apply(Op::SetSceneItems {
            scene,
            expected,
            new: items,
        })
    }

    /// Drops an item's layout for `canvas`, so it uses the default layout there.
    pub fn clear_item_layout(&mut self, id: ItemId, canvas: CanvasId) -> Result<Undo, SceneError> {
        let mut item = self.get_item(id)?.clone();
        item.overrides.remove(&canvas);
        self.replace_item(item)
    }

    /// Applies an undo (or redo) record and returns the record that reverses it.
    pub fn undo(&mut self, undo: Undo) -> Result<Undo, SceneError> {
        self.apply(undo.0)
    }

    // ----- internals -----

    fn replace_canvas(&mut self, new: Canvas) -> Result<Undo, SceneError> {
        let expected = self.get_canvas(new.id)?.clone();
        self.apply(Op::ReplaceCanvas { expected, new })
    }

    fn replace_source(&mut self, new: Source, next: Option<NextIds>) -> Result<Undo, SceneError> {
        let expected = self.get_source(new.id)?.clone();
        let next = next.unwrap_or_else(|| self.next.clone());
        self.apply_with(Op::ReplaceSource { expected, new }, next)
    }

    fn replace_item(&mut self, new: SceneItem) -> Result<Undo, SceneError> {
        let expected = self.get_item(new.id)?.clone();
        self.apply(Op::ReplaceItem { expected, new })
    }

    fn get_canvas(&self, id: CanvasId) -> Result<&Canvas, SceneError> {
        self.canvases.get(&id).ok_or(SceneError::UnknownCanvas(id))
    }

    fn get_source(&self, id: SourceId) -> Result<&Source, SceneError> {
        self.sources.get(&id).ok_or(SceneError::UnknownSource(id))
    }

    fn get_scene(&self, id: SceneId) -> Result<&Scene, SceneError> {
        self.scenes.get(&id).ok_or(SceneError::UnknownScene(id))
    }

    fn get_item(&self, id: ItemId) -> Result<&SceneItem, SceneError> {
        self.item(id)
            .map(|(_, i)| i)
            .ok_or(SceneError::UnknownItem(id))
    }

    fn filter_index(source: &Source, id: FilterId) -> Result<usize, SceneError> {
        source
            .filters
            .iter()
            .position(|f| f.id == id)
            .ok_or(SceneError::UnknownFilter(id))
    }

    fn apply(&mut self, op: Op) -> Result<Undo, SceneError> {
        let next = self.next.clone();
        self.apply_with(op, next)
    }

    /// Applies `op` to a copy, validates the copy, and commits it with `next` ids.
    /// The copy keeps the code simple and makes every edit all-or-nothing; collections
    /// hold hundreds of objects and edits are user-paced, on the control thread.
    /// A field edit is applied in place instead (`field.rs`).
    fn apply_with(&mut self, op: Op, next: NextIds) -> Result<Undo, SceneError> {
        nesting::check_op(&op)?;
        if Self::field_edit(&op) {
            return self.apply_field(op, next);
        }
        let mut draft = self.clone();
        draft.next = next;
        let mut inverse = draft.perform(op)?;
        // A group left with fewer than two members dissolves in the same step (ADR-0182).
        let settled = draft.settle_groups();
        if !settled.is_empty() {
            let mut all = settled;
            all.push(inverse);
            inverse = Op::Batch(all);
        }
        draft.validate()?;
        // A document loaded with its stinger placed stays editable (ADR-0140 decision
        // 1); an edit may not make it so.
        if let Some(id) = draft.placed_stinger()
            && self.placed_stinger().is_none()
        {
            return Err(SceneError::StingerPlaced(id));
        }
        *self = draft;
        self.generation = self.generation.wrapping_add(1);
        Ok(Undo(inverse))
    }

    /// Checks that an id being restored was issued and is free.
    fn restorable(issued: u32, raw: u32, in_use: bool) -> Result<(), SceneError> {
        if raw >= issued || in_use {
            Err(SceneError::UndoConflict)
        } else {
            Ok(())
        }
    }

    fn take_item(&mut self, id: ItemId) -> Result<(SceneId, usize, SceneItem), SceneError> {
        let scene_id = self
            .item_scene
            .get(&id)
            .copied()
            .ok_or(SceneError::UnknownItem(id))?;
        let scene = self
            .scenes
            .get_mut(&scene_id)
            .ok_or(SceneError::UnknownItem(id))?;
        let Some(index) = scene.items.iter().position(|item| item.id == id) else {
            return Err(SceneError::UnknownItem(id));
        };
        let item = scene.items.remove(index);
        self.item_scene.remove(&id);
        Ok((scene_id, index, item))
    }

    fn index_scene(&mut self, scene: &Scene) {
        for item in &scene.items {
            self.item_scene.insert(item.id, scene.id);
        }
    }

    fn unindex_scene(&mut self, scene: &Scene) {
        for item in &scene.items {
            self.item_scene.remove(&item.id);
        }
    }

    fn insert_item(
        &mut self,
        scene: SceneId,
        index: usize,
        item: SceneItem,
    ) -> Result<(), SceneError> {
        Self::restorable(self.next.item, item.id.0, self.item(item.id).is_some())?;
        let s = self
            .scenes
            .get_mut(&scene)
            .ok_or(SceneError::UnknownScene(scene))?;
        if index > s.items.len() {
            return Err(SceneError::IndexOutOfRange(index));
        }
        let id = item.id;
        s.items.insert(index, item);
        self.item_scene.insert(id, scene);
        Ok(())
    }

    /// Removes every item matching `content`, returning them with their positions in
    /// an order that `restore_items` puts back exactly.
    fn remove_items(&mut self, content: ItemContent) -> Vec<(SceneId, usize, SceneItem)> {
        let mut removed = Vec::new();
        for scene in self.scenes.values_mut() {
            let mut index = 0;
            let mut taken = 0;
            while index < scene.items.len() {
                if scene.items[index].content == content {
                    // Record the original position; restoring in ascending order then
                    // puts every item back exactly where it was.
                    let item = scene.items.remove(index);
                    self.item_scene.remove(&item.id);
                    removed.push((scene.id, index + taken, item));
                    taken += 1;
                } else {
                    index += 1;
                }
            }
        }
        removed
    }

    fn restore_items(&mut self, items: Vec<(SceneId, usize, SceneItem)>) -> Result<(), SceneError> {
        for (scene, index, item) in items {
            self.insert_item(scene, index, item)?;
        }
        Ok(())
    }

    fn item_mut(&mut self, id: ItemId) -> Result<&mut SceneItem, SceneError> {
        let scene_id = self
            .item_scene
            .get(&id)
            .copied()
            .ok_or(SceneError::UnknownItem(id))?;
        self.scenes
            .get_mut(&scene_id)
            .ok_or(SceneError::UnknownItem(id))?
            .items
            .iter_mut()
            .find(|item| item.id == id)
            .ok_or(SceneError::UnknownItem(id))
    }

    /// The stinger source when it is placed in a scene (ADR-0140 decision 1). A nested
    /// or global scene adds no placement of its own, so a direct item is the only way.
    pub fn placed_stinger(&self) -> Option<SourceId> {
        let id = self.transition.stinger.source?;
        self.scenes
            .values()
            .flat_map(|s| &s.items)
            .any(|i| i.content == ItemContent::Source(id))
            .then_some(id)
    }
}

/// Scenes, items and sources on air ([`SceneCollection::on_air`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnAir {
    /// Program scenes and every scene they nest, global scenes included.
    pub scenes: BTreeSet<SceneId>,
    /// The items of those scenes.
    pub items: BTreeSet<ItemId>,
    /// The sources those items show.
    pub sources: BTreeSet<SourceId>,
}

/// The first Show for on an item with no show style also sets the default fade, in
/// the same undo step (ADR-0252 decision 14). Clearing or changing a duration keeps
/// the style. A member of a group with group Scroll gets the fade too, which it may use.
pub(crate) fn first_show_for_style(item: &mut SceneItem, show_for_ms: Option<u32>) {
    if item.show_for_ms.is_none() && show_for_ms.is_some() && item.show_style.is_none() {
        item.show_style = Some(ShowStyle::default_fade());
    }
}
