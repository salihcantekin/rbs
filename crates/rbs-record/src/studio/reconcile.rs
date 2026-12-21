//! Bringing the engine in line with the studio's graph after a sync ([`Studio::reconcile`]):
//! the bind report's retired and created sources and filters, instances for what the
//! plan schedules, the program layers and the mixer's strips, one apply, then the
//! retired instances taken back. Split by what it reconciles (sources, filters,
//! strips) so each step reads on its own; the order of the steps is the contract.

use super::*;

impl Studio {
    /// Brings the engine in line with `self.graph`: entries for the sources a sync
    /// created and retired, instances for every scheduled source without one, the
    /// compositor's layers and the mixer's strips, one apply, then the retired instances
    /// taken back. Returns the nodes that did not join and the binder's problems.
    pub(super) fn reconcile(
        &mut self,
        sources: &SourceTypes,
        mut report: Option<BindReport>,
        strictness: Strictness,
    ) -> Result<(Vec<StartFailure>, Vec<BindProblem>), RecordError> {
        let mut failed = Vec::new();
        self.failed_nodes.clear();
        let mut gone: Vec<Entry> = Vec::new();
        // The preview scene's compositor and picture when studio mode ends, taken back
        // after the apply.
        let mut leaving: Vec<Added> = Vec::new();
        self.sync_before_apply(report.as_ref(), &mut leaving)?;
        let mut gone_filters: Vec<FilterEntry> = Vec::new();
        if let Some(report) = report.as_ref() {
            (gone, gone_filters) = self.take_report(report, &mut failed)?;
        }

        // Instances for the sources the plan schedules (only those are opened).
        let plan = self.graph.plan();
        let scheduled: BTreeSet<NodeId> = plan.order.iter().copied().collect();
        self.instantiate_sources(sources, &scheduled, strictness)?;

        // A stinger whose instance was made just now is armed before the apply.
        stinger::arm(
            &mut self.stinger_arm,
            &mut self.stinger_armed,
            &self.media_controls,
            &mut self.transitions,
            self.settings.canvas,
        );

        // Instances for the filters the plan schedules, warmed for their source's size.
        self.filter_problems = self.instantiate_filters(sources, &scheduled)?;
        self.source_adjusted = text_adjusted(&self.collection);
        // Inputs compensate their filters' latency before the new plan runs.
        self.apply_input_offsets(&scheduled);

        // Layers in link order of the final plan, strips per mixer input.
        self.send_program_layers(&plan);
        // Strips: until the swap, the old schedule may still feed inputs that leave, so
        // the strips sent before the apply cover the old and the new inputs; the ones of
        // inputs that left go after it.
        // A picture-and-sound source's producer is its sound node, known at bind time
        // like any other (ADR-0106).
        let shape = self.transition_mix();
        meters::ensure_sound_meters(self, &scheduled);
        let mut trimmed = self.stage_strips(shape.as_ref());
        if let Some(report) = report.as_ref() {
            self.send_hold_strips(report, false);
        }

        // Program-shown pages take a helper slot before preview-only ones (ADR-0109).
        self.browser_budget.grant(&browser_claims(
            &self.collection,
            &self.shown_by,
            &self.browser_background,
        ));
        self.drive_background_pages();
        let applied = self.send_marked(report.as_ref());
        if applied.is_ok()
            && let Some(report) = report.as_mut()
        {
            self.send_hold_strips(report, true);
            self.bound_mixer = report.mixers.get(&self.settings.canvas).cloned();
            if let Some(params) = self.restage_strips(shape.as_ref()) {
                trimmed = Some(params);
            }
        }
        if let (Some(params), Some(mixer)) = (trimmed, &mut self.mixer) {
            let _ = mixer.params.send(params);
        }
        let applied = applied?;
        self.record_failures(&applied, &mut failed);
        for e in gone.iter_mut() {
            take_instance(&mut self.engine, e, &mut self.pending_takes);
        }
        self.set_keys_input(sources);
        self.sync_text();
        for a in leaving {
            if !take(&mut self.engine, a) {
                self.pending_takes.push((a, None));
            }
        }
        self.take_back_filters(gone_filters);
        Ok((failed, self.problems.clone()))
    }

    /// What a sync reported, before the apply: the bound compositors and mixer, the
    /// retired source and filter entries (returned, to be taken back after the apply),
    /// levels, filter and live setting changes, entries for created sources, and a
    /// replaced source's old instance released before its replacement opens.
    fn take_report(
        &mut self,
        report: &BindReport,
        failed: &mut Vec<StartFailure>,
    ) -> Result<(Vec<Entry>, Vec<FilterEntry>), RecordError> {
        if program_retired(report, self.compositor, self.mixer.as_ref().map(|m| m.node)) {
            self.failure = Some("the program compositor or mixer was retired".to_owned());
            return Err(RecordError::NotBound("program compositor"));
        }
        self.problems = report.problems.clone();
        if let Some(b) = report
            .compositors
            .get(&(self.settings.canvas, Role::Program))
        {
            self.bound = b.clone();
        }
        for extra in &mut self.canvases.extras {
            if report.retired_compositors.contains(&extra.view.compositor) {
                self.failure = Some("a further canvas's compositor was retired".to_owned());
                return Err(RecordError::NotBound("program compositor"));
            }
            if let Some(b) = report.compositors.get(&(extra.canvas, Role::Program)) {
                extra.view.bound = b.clone();
            }
        }
        self.bound_mixer = report.mixers.get(&self.settings.canvas).cloned();
        let retired: BTreeSet<NodeId> = report.retired_sources.iter().copied().collect();
        let (old, kept): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| retired.contains(&e.state.node));
        self.entries = kept;
        for e in &old {
            self.media_controls.remove(&e.source);
            self.slideshows.detach(e.source);
        }
        let mut gone = old;
        self.note_levels(report);
        let gone_filters = self.note_filter_changes(report);
        self.note_live_changes(report);
        let collection = &self.collection;
        for (source_id, node) in &report.created_sources {
            let Some(source) = collection.source(*source_id) else {
                continue;
            };
            let entry = Entry::new(*source_id, *node, &source.name, &gone);
            self.entries.push(entry);
        }
        // A new entry (a loaded collection's, at start) reads its region at once.
        self.refresh_regions();
        self.refresh_cursor_placement();
        // Break before make: a replaced source's old instance (an exclusive camera)
        // is released before its replacement opens.
        if !report.replaced_sources.is_empty() {
            let mut first = self.graph.clone();
            for (_, _, new) in &report.replaced_sources {
                let _ = first.set_state(*new, Lifecycle::Standby);
                let _ = first.remove_node(*new);
            }
            let rest = meters::resting_sinks(self);
            let applied = meters::send_to(&mut self.engine, &first, &rest, false)?;
            failed.extend(engine_failures(&applied));
            for e in gone.iter_mut() {
                if !take_instance(&mut self.engine, e, &mut self.pending_takes) {
                    failed.push(StartFailure {
                        node: "source".to_owned(),
                        reason: format!("{}: did not close yet", e.state.name),
                    });
                }
            }
        }
        Ok((gone, gone_filters))
    }

    /// Writes the report's level changes before the apply, so a source that wakes in
    /// this apply follows the table with them (ADR-0107 decision 6, ADR-0152 decision
    /// 7). A failure shows as the source's `Unavailable` play state.
    fn note_levels(&mut self, report: &BindReport) {
        for &(id, level, on_return) in &report.level_changes {
            // `restart` starts at the range start on the return edge; `resume`
            // where it stopped (ADR-0152 decision 6, ADR-0108 decision 10).
            if let (Some(control), Some(on_return)) = (self.media_controls.get(&id), on_return) {
                control.set_on_return(rbs_sources::media_return_edge(on_return));
            }
            // A running page with `restart` reloads on its on-air edge; the
            // runner keeps the last picture until the new first paint, at most
            // 2 s (ADR-0152 decisions 6 and 9, ADR-0149 decision 2). A page that
            // wakes on this edge is not running yet and loads once.
            self.guests.set_level(id, level);
            let was_on_air = self.on_air_levels.contains(&id);
            if level == Level::OnAir {
                self.on_air_levels.insert(id);
            } else {
                self.on_air_levels.remove(&id);
            }
            if let (false, Level::OnAir, Some(OnReturn::Restart), Some(control)) =
                (was_on_air, level, on_return, self.browser_controls.get(&id))
            {
                if control.helper_running() {
                    control.send(&rbs_sources::BrowserMessage::Reload {
                        bypass_cache: false,
                    });
                }
            }
        }
        self.refresh_browser_background();
        // Armed before its on-air membership is written (ADR-0140 decision 4).
        stinger::arm(
            &mut self.stinger_arm,
            &mut self.stinger_armed,
            &self.media_controls,
            &mut self.transitions,
            self.settings.canvas,
        );
        for (id, control) in &self.media_controls {
            let _ = control.set_on_air(self.binder.level_of(*id).0 == Level::OnAir);
        }
        for (id, control) in &self.ndi_controls {
            // Off-scene NDI sources drop video to audio-only while sound stays
            // continuous (ADR-0229 decision 8).
            control.set_shown(self.binder.level_of(*id).0 >= Level::Shown);
        }
    }

    /// The report's retired filters leave the entries (returned, to be taken back after
    /// the apply), created ones get an entry, changed ones get their values sent.
    fn note_filter_changes(&mut self, report: &BindReport) -> Vec<FilterEntry> {
        let collection = &self.collection;
        let retired_filters: BTreeSet<NodeId> = report.retired_filters.iter().copied().collect();
        let (old_filters, kept_filters): (Vec<FilterEntry>, Vec<FilterEntry>) =
            std::mem::take(&mut self.filters)
                .into_iter()
                .partition(|f| retired_filters.contains(&f.node));
        self.filters = kept_filters;
        for (filter, node) in &report.created_filters {
            let Some(source) = collection
                .sources()
                .find(|s| s.filters.iter().any(|f| f.id == *filter))
            else {
                continue;
            };
            self.filters.push(FilterEntry {
                filter: *filter,
                source: source.id,
                node: *node,
                instance: None,
                scheduled: false,
                fed: false,
            });
        }
        for (filter, _) in &report.changed_filters {
            let values = filter_of(collection, *filter)
                .map(|(kind, settings)| kind.values_lenient(&settings).0);
            if let (Some(values), Some(entry)) = (
                values,
                self.filters.iter_mut().find(|f| f.filter == *filter),
            ) {
                if let Some(instance) = &mut entry.instance {
                    instance.sender().send(values);
                }
            }
        }
        old_filters
    }

    /// Live media keys, browser page options, NDI latency/sound, slide show and text
    /// settings reach the running instances without new nodes (ADR-0108 decision 12,
    /// ADR-0149 decision 1, ADR-0229 decision 9).
    fn note_live_changes(&mut self, report: &BindReport) {
        let collection = &self.collection;
        // Live media keys go to the control handle; the nodes stay (ADR-0108
        // decision 12).
        for (source, _, keys) in &report.live_changed {
            if let (Some(s), Some(control)) =
                (collection.source(*source), self.media_controls.get(source))
            {
                // The command checked the settings before the document write
                // (`validate_settings`), so a refusal here changes nothing.
                let _ = rbs_sources::apply_media_live(control, &s.settings, keys);
            }
            // Browser page options reach the running page without a restart
            // (ADR-0149 decision 1).
            if let (Some(s), Some(control)) = (
                collection.source(*source),
                self.browser_controls.get(source),
            ) {
                let _ = rbs_sources::apply_browser_live(control, &s.settings);
            }
            // NDI latency and sound toggle apply live without reopening the stream
            // (ADR-0229 decision 9).
            if let (Some(s), Some(control)) =
                (collection.source(*source), self.ndi_controls.get(source))
            {
                let cfg = rbs_sources::ndi::read_settings(&s.settings);
                control.apply_live(cfg.latency.as_millis() as u32, cfg.sound);
            }
            // The SRT source's `sound` applies live (ADR-0275 decision 4).
            if let (Some(s), Some(control)) = (
                collection.source(*source),
                self.guests.srt_control_of(*source),
            ) {
                control.apply_live(rbs_sources::srt::read_settings(&s.settings).sound);
            }
            adopt::slideshow_live(&mut self.slideshows, collection, *source);
        }
        if let Some(worker) = self.text.as_mut() {
            for (source, _) in &report.changed_sources {
                if let Some(s) = collection.source(*source) {
                    let settings = rbs_sources::text::read_text_lenient(&s.settings).0;
                    worker.set_settings(*source, settings);
                }
            }
        }
    }

    /// Instances for the sources the plan schedules (only those are opened), and the
    /// controls of the sources that left dropped.
    fn instantiate_sources(
        &mut self,
        sources: &SourceTypes,
        scheduled: &BTreeSet<NodeId>,
        strictness: Strictness,
    ) -> Result<(), RecordError> {
        // Sources that keep their instance keep their control; the others leave.
        // A control stays while its source is bound, also after its instance failed:
        // it holds the browser engine reason the source shows and the install looks
        // for (ADR-0145). A new instance replaces it.
        let bound: BTreeSet<SourceId> = self.entries.iter().map(|e| e.source).collect();
        self.browser_controls
            .retain(|source, _| bound.contains(source));
        self.ndi_controls.retain(|source, _| bound.contains(source));
        self.guests.retain(&bound);
        // Shared browser budget and helper tree (ADR-0109); captures use canvas size/rate.
        let (width, height) = self.size;
        let ctx = InstanceContext::new(self.engine.clock(), self.settings.audio_graph)
            .with_browser(Arc::clone(&self.browser_budget), self.browser_tree.clone())
            .with_canvas(Size::new(width, height), self.fps)
            .with_cursor_override(self.cursor_override);
        // The entries are out of `self` while their instances are made, and back before
        // any return.
        let mut entries = std::mem::take(&mut self.entries);
        let made = entries
            .iter_mut()
            .try_for_each(|entry| self.instantiate(entry, sources, &ctx, scheduled, strictness));
        self.entries = entries;
        made
    }

    /// One entry's instance, when the plan schedules it (or it runs a background page)
    /// and it has none; the sound half of a media source joins once its sound node is
    /// scheduled.
    fn instantiate(
        &mut self,
        entry: &mut Entry,
        sources: &SourceTypes,
        ctx: &InstanceContext,
        scheduled: &BTreeSet<NodeId>,
        strictness: Strictness,
    ) -> Result<(), RecordError> {
        let audio_partition = self.settings.partitions.audio;
        // The sound half of a media source joins once its sound node is scheduled.
        // It is marked adopted only after the engine took it; a failed adopt drops
        // it (the source then plays without sound) and reports the error.
        if let (Some(instance), Some(node)) = (
            entry.instance.as_mut(),
            self.binder.sound_node(entry.source),
        ) && scheduled.contains(&node)
            && matches!(instance.sound, SoundHalf::Held(_))
            && let SoundHalf::Held(sound) = std::mem::replace(&mut instance.sound, SoundHalf::None)
        {
            self.engine.adopt::<()>(audio_partition, node, sound)?;
            instance.sound = SoundHalf::Adopted(node, audio_partition);
        }
        // A rename updates the collection without rebuilding the node: keep the
        // name the UI and diagnostics show in step with it.
        if let Some(source) = self.collection.source(entry.source) {
            entry.state.name = source.name.clone();
        }
        entry.scheduled = in_plan(&self.binder, entry, scheduled);
        // A background page needs its instance while its picture node is not
        // scheduled: the control handle runs its helper (ADR-0149 decision 5).
        let background = self.browser_background.contains(&entry.source);
        if !(entry.scheduled || background) || entry.instance.is_some() {
            return Ok(());
        }
        // Break before make: the instance it replaces still holds the device.
        if self
            .pending_takes
            .iter()
            .any(|(_, s)| *s == Some(entry.source))
        {
            entry.state.failed = Some(WAITING.to_owned());
            return Ok(());
        }
        let Some(source) = self.collection.source(entry.source) else {
            return Ok(());
        };
        let entry_ctx = ctx.clone().with_mapping(entry.mapping.clone());
        let instance = match sources.instantiate(source, &entry_ctx) {
            Ok(i) => {
                entry.state.failed = None;
                entry.state.fault = None;
                i
            }
            Err(error) if strictness == Strictness::Strict => {
                return Err(RecordError::Source {
                    name: entry.state.name.clone(),
                    error,
                });
            }
            Err(error) => {
                entry.state.fault = Some(error.fault());
                entry.state.failed = Some(error.to_string());
                return Ok(());
            }
        };
        self.adopt_instance(entry, instance, sources, scheduled, strictness)
    }

    /// Hands a new instance's nodes to the engine, by the kind of instance, and records
    /// it on the entry.
    fn adopt_instance(
        &mut self,
        entry: &mut Entry,
        instance: SourceInstance,
        sources: &SourceTypes,
        scheduled: &BTreeSet<NodeId>,
        strictness: Strictness,
    ) -> Result<(), RecordError> {
        let audio_partition = self.settings.partitions.audio;
        match instance {
            SourceInstance::Video(v) => {
                entry.state.adapter = v.adapter;
                entry.state.target = v.target.as_str().to_owned();
                self.engine
                    .adopt::<GpuRuntime>(RENDER, entry.state.node, Box::new(v.node))?;
                entry.instance = Some(render_instance(Watch::Video(v.stats)));
            }
            SourceInstance::Still(st) => {
                // Needs no adapter or permission (ADR-0074).
                self.engine
                    .adopt::<GpuRuntime>(RENDER, entry.state.node, Box::new(st.node))?;
                entry.instance = Some(render_instance(Watch::Video(st.stats)));
            }
            SourceInstance::Audio(a) => self.adopt_audio(entry, *a)?,
            SourceInstance::Media(m) => {
                // The picture node in the render partition, the same way as a
                // still; the sound node in the audio partition at the binder's
                // sound node, the mixer's producer (ADR-0106, ADR-0108).
                // The instance is recorded right after the picture node is adopted,
                // so a failed sound adopt leaves no picture node the studio does
                // not know about.
                let m = *m;
                entry.state.adapter = m.adapter;
                // Before the apply that prepares it (ADR-0107 decision 6, ADR-0152
                // decision 7): the binder's current level and `on_return`.
                let (level, on_return) = self.binder.level_of(entry.source);
                if let Some(on_return) = on_return {
                    m.control
                        .set_on_return(rbs_sources::media_return_edge(on_return));
                }
                // A file added while running waits on its first picture until Play;
                // one the studio loaded follows `on_return` from its first show.
                if self.take_held_media(entry.source) {
                    m.control.hold_until_play();
                }
                let _ = m.control.set_on_air(level == Level::OnAir);
                self.engine
                    .adopt::<GpuRuntime>(RENDER, entry.state.node, Box::new(m.picture))?;
                m.control
                    .set_pause_release(self.settings.media_pause_release);
                self.media_controls.insert(entry.source, m.control);
                let instance = entry
                    .instance
                    .insert(render_instance(Watch::Media(m.stats)));
                match self.binder.sound_node(entry.source) {
                    Some(node) if scheduled.contains(&node) => {
                        self.engine
                            .adopt::<()>(audio_partition, node, Box::new(m.sound))?;
                        instance.sound = SoundHalf::Adopted(node, audio_partition);
                    }
                    Some(_) => instance.sound = SoundHalf::Held(Box::new(m.sound)),
                    // No audio partition: no sound node, and the worker decodes
                    // no sound.
                    None => {}
                }
            }
            SourceInstance::AudioFile(a) => self.adopt_audio_file(entry, *a)?,
            SourceInstance::Text(t) => {
                // Render partition (ADR-0129). The worker owns the picture sender.
                let t = *t;
                self.engine
                    .adopt::<GpuRuntime>(RENDER, entry.state.node, Box::new(t.node))?;
                let worker = text_worker(
                    &mut self.text,
                    &self.text_io,
                    self.engine.clock(),
                    sources,
                    &self.text_live,
                );
                worker.attach(entry.source, t.frames, t.settings);
                self.text_attached.insert(entry.source);
                entry.instance = Some(render_instance(Watch::Text(t.stats)));
            }
            SourceInstance::Slideshow(s) => {
                adopt_slideshow(&mut self.engine, &mut self.slideshows, entry, *s)?;
            }
            SourceInstance::Browser(b) => {
                // Size from the page settings (ADR-0109). No audio partition: the
                // feed drops the page's sound.
                let size = b.node.picture_size();
                self.browser_controls.insert(entry.source, b.node.control());
                let sound = self.binder.sound_node(entry.source);
                let halves = (Box::new(b.node) as _, Box::new(b.sound) as _);
                let watch = Watch::Sized { size };
                let to = (sound, scheduled, audio_partition);
                adopt_with_sound(&mut self.engine, entry, halves, watch, to)?;
            }
            SourceInstance::Guest(g) => {
                let sound = self.binder.sound_node(entry.source);
                let level = self.binder.level_of(entry.source).0;
                let counted = decode_sessions(&self.collection, entry.source);
                let to = (sound, scheduled, audio_partition);
                self.guests
                    .adopt(&mut self.engine, entry, *g, (level, counted), to)?;
            }
            SourceInstance::Srt(s) => {
                // Standby until the host has read its secrets and starts the worker
                // (spec `srt-source.md`, "Secrets").
                let sound = self.binder.sound_node(entry.source);
                let level = self.binder.level_of(entry.source).0;
                let counted = decode_sessions(&self.collection, entry.source);
                let to = (sound, scheduled, audio_partition);
                self.guests
                    .adopt_srt(&mut self.engine, entry, *s, (level, counted), to)?;
            }
            SourceInstance::Ndi(n) => {
                let n = *n;
                let control = Arc::clone(&n.control);
                let _ = control.start();
                self.ndi_controls.insert(entry.source, control);
                let sound = self.binder.sound_node(entry.source);
                let halves = (Box::new(n.node) as _, Box::new(n.sound) as _);
                let watch = Watch::Video(n.stats);
                let to = (sound, scheduled, audio_partition);
                adopt_with_sound(&mut self.engine, entry, halves, watch, to)?;
            }
            _ => {
                if strictness == Strictness::Strict {
                    return Err(RecordError::UnsupportedSource(entry.state.name.clone()));
                }
                entry.state.failed = Some("unsupported instance kind".to_owned());
            }
        }
        Ok(())
    }

    /// An audio input's node on the audio partition, with its meter and its sync offset
    /// sent before the node runs.
    fn adopt_audio(
        &mut self,
        entry: &mut Entry,
        a: rbs_sources::AudioSource,
    ) -> Result<(), RecordError> {
        entry.state.adapter = a.adapter;
        entry.state.target = a.endpoint.as_str().to_owned();
        let meter = meters::for_source(&mut self.meters, entry.source, &self.settings.audio_graph);
        let partition = self.settings.partitions.audio;
        let mut offset = a.offset;
        // Sent before the node runs, so its first block already has it. The
        // filter latency is compensated after the filters below are made
        // (ADR-0130 decision 4).
        let mut sent_offset_ns = 0;
        if let Some(&ns) = self.settings.audio_offsets.get(&entry.source) {
            offset.send(input_params(ns));
            sent_offset_ns = ns;
        }
        self.engine
            .adopt::<()>(partition, entry.state.node, Box::new(a.node))?;
        entry.instance = Some(Instance {
            partition,
            gpu: false,
            watch: Watch::Audio(a.stats, meter),
            offset: Some(offset),
            sent_offset_ns,
            sound: SoundHalf::None,
        });
        Ok(())
    }

    /// A sound file (ADR-0277): its sound node is the source's entry node, in the audio
    /// partition; its control joins the media files' (`media.*`, the playback card).
    fn adopt_audio_file(
        &mut self,
        entry: &mut Entry,
        a: rbs_sources::AudioFileSource,
    ) -> Result<(), RecordError> {
        entry.state.adapter = a.adapter;
        // As a media file (ADR-0108 decision 10, ADR-0152 decision 7): the binder's
        // level and `on_return` before the apply that prepares it, and a file added
        // while running waits for Play.
        let (level, on_return) = self.binder.level_of(entry.source);
        if let Some(on_return) = on_return {
            a.control
                .set_on_return(rbs_sources::media_return_edge(on_return));
        }
        if self.take_held_media(entry.source) {
            a.control.hold_until_play();
        }
        let _ = a.control.set_on_air(level == Level::OnAir);
        a.control
            .set_pause_release(self.settings.media_pause_release);
        let meter = meters::for_source(&mut self.meters, entry.source, &self.settings.audio_graph);
        let partition = self.settings.partitions.audio;
        self.engine
            .adopt::<()>(partition, entry.state.node, Box::new(a.sound))?;
        self.media_controls.insert(entry.source, a.control);
        entry.instance = Some(Instance {
            partition,
            gpu: false,
            watch: Watch::Sound(meter),
            offset: None,
            sent_offset_ns: 0,
            sound: SoundHalf::None,
        });
        Ok(())
    }

    /// Instances for the filters the plan schedules; returns the stored settings
    /// adjusted on the way (and the filters that could not be made).
    fn instantiate_filters(
        &mut self,
        sources: &SourceTypes,
        scheduled: &BTreeSet<NodeId>,
    ) -> Result<Vec<FilterSettingsAdjusted>, RecordError> {
        let collection = &self.collection;
        let mut adjusted = Vec::new();
        for entry in &mut self.filters {
            let Some((kind, settings)) = filter_of(collection, entry.filter) else {
                continue;
            };
            let (values, keys) = kind.values_lenient(&settings);
            adjusted.extend(keys.into_iter().map(|key| FilterSettingsAdjusted {
                filter: entry.filter,
                key,
            }));
            if entry.instance.is_some() || !scheduled.contains(&entry.node) {
                continue;
            }
            match kind {
                FilterKind::Video(ty) => {
                    let (node, instance) =
                        pointer::video_filter(&self.entries, entry, ty, values, sources);
                    self.engine.adopt::<GpuRuntime>(RENDER, entry.node, node)?;
                    entry.instance = Some(instance);
                }
                FilterKind::Audio(ty) => {
                    let graph = self.settings.audio_graph;
                    let setup = DspSetup::new(graph.format, graph.block_frames);
                    // A filter that cannot be made passes audio through, so its source
                    // stays audible; the filter is reported (ADR-0082 decision 8).
                    let (node, (sender, meter, stats)) =
                        match AudioFilterNode::new(ty, setup, values) {
                            Ok(made) => made,
                            Err(_) => {
                                adjusted.push(FilterSettingsAdjusted {
                                    filter: entry.filter,
                                    key: FILTER_UNAVAILABLE.to_owned(),
                                });
                                AudioFilterNode::pass_through(ty, setup, values)
                            }
                        };
                    self.engine.adopt::<()>(
                        self.settings.partitions.audio,
                        entry.node,
                        Box::new(node),
                    )?;
                    entry.instance = Some(FilterInstance::Audio {
                        sender,
                        meter,
                        stats,
                    });
                }
            }
        }
        Ok(adjusted)
    }

    /// The strips of the bound mixer's inputs, with the running transition's shape.
    fn bound_strips(&self, shape: Option<&transition::MixShape>) -> Option<Vec<MixStrip>> {
        let bound = self.bound_mixer.as_ref()?;
        let mut strips: Vec<MixStrip> = bound
            .inputs
            .iter()
            .map(|input| MixStrip {
                producer: input.producer,
                source: input.source,
                meter: self.meters.get(&input.source).cloned(),
                audio: self.mix.get(&input.source).copied().unwrap_or_default(),
                ramp: None,
            })
            .collect();
        if let Some(shape) = shape {
            shape.apply(&mut strips);
        }
        Some(strips)
    }

    /// Before the apply: sends the strips of the new inputs and of the old ones that
    /// may still feed the mixer until the swap; returns the trimmed parameters (the new
    /// inputs only) to send after it, when some old ones are leaving.
    fn stage_strips(&mut self, shape: Option<&transition::MixShape>) -> Option<MixerParams> {
        if self.mixer.is_none() || self.bound_mixer.is_none() {
            return None;
        }
        let live: BTreeSet<SourceId> = self.entries.iter().map(|e| e.source).collect();
        self.meters.retain(|s, _| live.contains(s));
        let staged = self.bound_strips(shape)?;
        let mixer = self.mixer.as_mut()?;
        let mut union = staged.clone();
        union.extend(
            self.strips
                .iter()
                .filter(|old| !staged.iter().any(|n| n.producer == old.producer))
                .cloned(),
        );
        let _ = mixer.params.send(mixer_params(
            &union,
            &mixer.master,
            &self.buses,
            &self.solo,
            self.meters_on,
        ));
        let trimmed = (union.len() != staged.len()).then(|| {
            mixer_params(
                &staged,
                &mixer.master,
                &self.buses,
                &self.solo,
                self.meters_on,
            )
        });
        self.strips = staged;
        trimmed
    }

    /// After a successful apply: the strips of the mixer the apply bound, as parameters
    /// to send, when its inputs differ from the strips last staged.
    fn restage_strips(&mut self, shape: Option<&transition::MixShape>) -> Option<MixerParams> {
        self.mixer.as_ref()?;
        let new = self.bound_strips(shape)?;
        let same = new.len() == self.strips.len()
            && new.iter().zip(&self.strips).all(|(left, right)| {
                left.producer == right.producer && left.source == right.source
            });
        if same {
            return None;
        }
        let mixer = self.mixer.as_ref()?;
        let params = mixer_params(&new, &mixer.master, &self.buses, &self.solo, self.meters_on);
        self.strips = new;
        Some(params)
    }

    /// Takes back the instances of the filters the sync retired, or keeps them for
    /// [`Studio::service`] while their partition's swap is in flight.
    fn take_back_filters(&mut self, gone_filters: Vec<FilterEntry>) {
        for f in gone_filters {
            if let Some(instance) = &f.instance {
                let a = match instance {
                    FilterInstance::Video(..) => Added {
                        node: f.node,
                        partition: RENDER,
                        gpu: true,
                    },
                    FilterInstance::Audio { .. } => Added {
                        node: f.node,
                        partition: self.settings.partitions.audio,
                        gpu: false,
                    },
                };
                if !take(&mut self.engine, a) {
                    self.pending_takes.push((a, None));
                }
            }
        }
    }
}

/// The source's type counts toward the decode-session cap (its record's
/// `decode_sessions`, ADR-0275 decision 7).
fn decode_sessions(collection: &SceneCollection, source: SourceId) -> bool {
    collection
        .source(source)
        .and_then(|s| rbs_sources::source_type(&s.type_id))
        .is_some_and(|t| t.decode_sessions)
}
