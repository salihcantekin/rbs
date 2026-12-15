//! Invariant validation for [`super::SceneCollection`].

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{
    CanvasId, DISPLAY_SOURCE_TYPE, Fallback, ItemContent, SceneId, SceneScope, show_for_is_valid,
};

use super::{
    MAX_CANVAS_SIDE, MAX_FRAME_RATE, MAX_LAYERS, MAX_NESTING_DEPTH, SceneCollection, SceneError,
    check_name, check_settings, check_type, groups,
};

impl SceneCollection {
    /// The index names the scene that actually holds each item, and nothing else.
    pub(super) fn item_index_matches(&self) -> bool {
        let mut seen = 0usize;
        for scene in self.scenes.values() {
            for item in &scene.items {
                if self.item_scene.get(&item.id) != Some(&scene.id) {
                    return false;
                }
                seen += 1;
            }
        }
        seen == self.item_scene.len()
    }

    /// Checks every invariant of the scene model spec.
    pub(super) fn validate(&self) -> Result<(), SceneError> {
        self.validate_no_nested_scenes()?;
        debug_assert!(
            self.item_index_matches(),
            "the item index does not match the scenes"
        );
        if !self.glide.is_valid() {
            return Err(SceneError::InvalidGlide);
        }
        if !self.transition.is_valid() {
            return Err(SceneError::InvalidTransition);
        }
        if let Some(id) = self.transition.stinger.source {
            self.get_source(id)?;
        }
        let mut names = BTreeSet::new();
        for c in self.canvases.values() {
            check_name(&c.name)?;
            if !names.insert(c.name.as_str()) {
                return Err(SceneError::DuplicateName(c.name.clone()));
            }
            if !c.master.is_valid() {
                return Err(SceneError::InvalidVolume);
            }
            if let Some(f) = c.follow {
                let target = self
                    .canvases
                    .get(&f)
                    .ok_or(SceneError::InvalidFollow(c.id))?;
                if f == c.id || target.follow.is_some() {
                    return Err(SceneError::InvalidFollow(c.id));
                }
            }
            if let Fallback::Scene(scene) = c.fallback {
                let shown = self.get_scene(scene)?;
                if c.follow.is_none() || !allowed_on(shown.scope, c.id) {
                    return Err(SceneError::InvalidFollow(c.id));
                }
            }
            if c.size.width == 0
                || c.size.height == 0
                || c.layout_size.width == 0
                || c.layout_size.height == 0
            {
                return Err(SceneError::EmptyCanvas);
            }
            if c.size.width > MAX_CANVAS_SIDE
                || c.size.height > MAX_CANVAS_SIDE
                || c.layout_size.width > MAX_CANVAS_SIDE
                || c.layout_size.height > MAX_CANVAS_SIDE
            {
                return Err(SceneError::CanvasTooLarge);
            }
            let rate = c.frame_rate.per_second();
            if u64::from(rate.num()) > u64::from(MAX_FRAME_RATE) * u64::from(rate.den()) {
                return Err(SceneError::FrameRateTooHigh);
            }
            for shown in [c.program, c.preview].into_iter().flatten() {
                let scene = self.get_scene(shown)?;
                if !allowed_on(scene.scope, c.id) {
                    return Err(SceneError::ScopeViolation(shown));
                }
            }
        }
        self.check_globals()?;
        let mut names = BTreeSet::new();
        let mut filters = BTreeSet::new();
        for s in self.sources.values() {
            check_name(&s.name)?;
            if !names.insert(s.name.as_str()) {
                return Err(SceneError::DuplicateName(s.name.clone()));
            }
            check_type(&s.type_id)?;
            check_settings(&s.settings)?;
            if !s.audio.volume_is_valid() {
                return Err(SceneError::InvalidVolume);
            }
            if !s.audio.sync_offset_is_valid() {
                return Err(SceneError::InvalidSyncOffset);
            }
            if s.glide.is_some_and(|g| !g.is_valid()) {
                return Err(SceneError::InvalidGlide);
            }
            if s.chrome.is_some() && s.type_id.as_str() != DISPLAY_SOURCE_TYPE {
                return Err(SceneError::ChromeNotDisplay);
            }
            for f in &s.filters {
                if !filters.insert(f.id) {
                    return Err(SceneError::DuplicateFilter(f.id));
                }
                check_type(&f.type_id)?;
                check_settings(&f.settings)?;
            }
        }
        self.validate_buses(&mut filters)?;
        let mut names = BTreeSet::new();
        let globals: BTreeSet<SceneId> = self.canvases.values().filter_map(|c| c.globals).collect();
        for s in self.scenes.values() {
            check_name(&s.name)?;
            groups::validate_scene(s)?;
            self.validate_group_scrolls(s)?;
            // A global scene is never listed, so its name never takes one from the
            // user (ADR-0065).
            if !globals.contains(&s.id) && !names.insert(s.name.as_str()) {
                return Err(SceneError::DuplicateName(s.name.clone()));
            }
            if let SceneScope::Canvas(c) = s.scope {
                self.get_canvas(c)?;
            }
            if let Some(audio) = &s.audio {
                // A global scene is never on air, so levels there would be dead data.
                if globals.contains(&s.id) {
                    return Err(SceneError::GlobalScene(s.id));
                }
                for (source, level) in &audio.levels {
                    self.get_source(*source)?;
                    if !level.is_valid() {
                        return Err(SceneError::InvalidVolume);
                    }
                }
            }
            for item in &s.items {
                if !show_for_is_valid(item.show_for_ms) {
                    return Err(SceneError::InvalidShowFor);
                }
                if item.show_style.as_ref().is_some_and(|st| !st.is_valid()) {
                    return Err(SceneError::InvalidShowStyle);
                }
                for (canvas, layout) in std::iter::once((None, &item.layout))
                    .chain(item.overrides.iter().map(|(c, l)| (Some(*c), l)))
                {
                    if let Some(c) = canvas {
                        self.get_canvas(c)?;
                        // An override for a canvas that can never show the scene is
                        // dead data and would hide mistakes.
                        if !allowed_on(s.scope, c) {
                            return Err(SceneError::ScopeViolation(s.id));
                        }
                    }
                    if !layout.is_valid() {
                        return Err(SceneError::InvalidLayout);
                    }
                    if matches!(item.content, ItemContent::Scene(_)) && !layout.crop.is_none() {
                        return Err(SceneError::CropOnScene(item.id));
                    }
                    if matches!(item.content, ItemContent::Scene(_)) && !layout.style.is_plain() {
                        return Err(SceneError::StyleOnScene(item.id));
                    }
                    if matches!(item.content, ItemContent::Scene(_)) && layout.scroll.is_some() {
                        return Err(SceneError::ScrollOnScene(item.id));
                    }
                }
                match item.content {
                    ItemContent::Source(id) => {
                        self.get_source(id)?;
                    }
                    ItemContent::Scene(child) => {
                        let nested = self.get_scene(child)?;
                        if !may_nest(s.scope, nested.scope) {
                            return Err(SceneError::ScopeViolation(child));
                        }
                    }
                }
            }
        }
        self.check_acyclic()?;
        self.check_size()
    }

    /// The global-scene invariants (ADR-0065): scoped to its own canvas, shown and
    /// nested nowhere, nesting nothing.
    fn check_globals(&self) -> Result<(), SceneError> {
        let globals: BTreeSet<SceneId> = self.canvases.values().filter_map(|c| c.globals).collect();
        if globals.is_empty() {
            return Ok(());
        }
        for c in self.canvases.values() {
            let Some(g) = c.globals else { continue };
            let scene = self.get_scene(g)?;
            if scene.scope != SceneScope::Canvas(c.id)
                || scene
                    .items
                    .iter()
                    .any(|i| matches!(i.content, ItemContent::Scene(_)))
            {
                return Err(SceneError::GlobalScene(g));
            }
        }
        for c in self.canvases.values() {
            for shown in [c.program, c.preview].into_iter().flatten() {
                if globals.contains(&shown) {
                    return Err(SceneError::GlobalScene(shown));
                }
            }
        }
        for s in self.scenes.values() {
            for item in &s.items {
                if let ItemContent::Scene(child) = item.content
                    && globals.contains(&child)
                {
                    return Err(SceneError::GlobalScene(child));
                }
            }
        }
        Ok(())
    }

    /// Nesting depth and flattened layer count per scene, memoised; recursion is cut
    /// off at the depth limit, so it is bounded.
    fn check_size(&self) -> Result<(), SceneError> {
        fn measure(
            col: &SceneCollection,
            scene: SceneId,
            level: usize,
            memo: &mut BTreeMap<SceneId, (usize, u64)>,
        ) -> Result<(usize, u64), SceneError> {
            if let Some(&known) = memo.get(&scene) {
                return Ok(known);
            }
            if level > MAX_NESTING_DEPTH {
                return Err(SceneError::NestingTooDeep(scene));
            }
            let mut depth = 1;
            let mut layers: u64 = 0;
            for item in &col.get_scene(scene)?.items {
                match item.content {
                    ItemContent::Source(_) => layers = layers.saturating_add(1),
                    ItemContent::Scene(child) => {
                        let (d, l) = measure(col, child, level + 1, memo)?;
                        depth = depth.max(d + 1);
                        layers = layers.saturating_add(l);
                    }
                }
            }
            if depth > MAX_NESTING_DEPTH {
                return Err(SceneError::NestingTooDeep(scene));
            }
            if layers > MAX_LAYERS {
                return Err(SceneError::TooManyLayers(scene));
            }
            memo.insert(scene, (depth, layers));
            Ok((depth, layers))
        }
        let mut memo = BTreeMap::new();
        for &scene in self.scenes.keys() {
            measure(self, scene, 1, &mut memo)?;
        }
        // A scene a canvas may show is drawn with that canvas's global scene
        // (ADR-0065): together they stay within the limit.
        for c in self.canvases.values() {
            let Some(g) = c.globals else { continue };
            let extra = memo.get(&g).map_or(0, |m| m.1);
            if extra == 0 {
                continue;
            }
            for s in self
                .scenes
                .values()
                .filter(|s| s.id != g && allowed_on(s.scope, c.id))
            {
                let own = memo.get(&s.id).map_or(0, |m| m.1);
                if own.saturating_add(extra) > MAX_LAYERS {
                    return Err(SceneError::TooManyLayers(s.id));
                }
            }
        }
        Ok(())
    }

    /// Nesting must form a DAG: depth-first search with colours.
    fn check_acyclic(&self) -> Result<(), SceneError> {
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            Open,
            Done,
        }
        let mut marks: BTreeMap<SceneId, Mark> = BTreeMap::new();
        for &root in self.scenes.keys() {
            if marks.contains_key(&root) {
                continue;
            }
            // Stack of (scene, next child index to visit).
            let mut stack: Vec<(SceneId, usize)> = vec![(root, 0)];
            marks.insert(root, Mark::Open);
            while let Some((scene, child)) = stack.last().copied() {
                let items = &self.scenes[&scene].items;
                let next =
                    items[child.min(items.len())..]
                        .iter()
                        .enumerate()
                        .find_map(|(offset, i)| match i.content {
                            ItemContent::Scene(s) => Some((child + offset, s)),
                            ItemContent::Source(_) => None,
                        });
                match next {
                    None => {
                        marks.insert(scene, Mark::Done);
                        stack.pop();
                    }
                    Some((at, nested)) => {
                        if let Some(top) = stack.last_mut() {
                            top.1 = at + 1;
                        }
                        match marks.get(&nested) {
                            Some(Mark::Open) => return Err(SceneError::NestingCycle(nested)),
                            Some(Mark::Done) => {}
                            None => {
                                marks.insert(nested, Mark::Open);
                                stack.push((nested, 0));
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// True if a scene with `scope` may be shown on `canvas`.
pub(crate) fn allowed_on(scope: SceneScope, canvas: CanvasId) -> bool {
    match scope {
        SceneScope::Shared => true,
        SceneScope::Canvas(c) => c == canvas,
    }
}

/// True if a scene with scope `child` may be nested in one with scope `parent`: a
/// shared scene may be shown anywhere, so it may only nest shared scenes.
fn may_nest(parent: SceneScope, child: SceneScope) -> bool {
    match (parent, child) {
        (_, SceneScope::Shared) => true,
        (SceneScope::Canvas(p), SceneScope::Canvas(c)) => p == c,
        (SceneScope::Shared, SceneScope::Canvas(_)) => false,
    }
}
