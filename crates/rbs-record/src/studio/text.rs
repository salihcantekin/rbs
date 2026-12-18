//! Text sources on the running studio (ADR-0129): the text worker's inputs, timers,
//! live values and fonts, and the wait for entering texts before a scene change.

use super::*;

impl Studio {
    /// Sets the text worker's file access and wall clock (tests, hosts). Takes effect
    /// for a worker made after this call.
    pub fn set_text_io(&mut self, files: Arc<dyn FileProbe>, wall: Arc<dyn TextClock>) {
        self.text_io = (files, Some(wall));
    }

    /// The text sources whose settings window is open: they are kept up to date even
    /// off air (ADR-0129 decision 7).
    pub fn set_text_watched(&mut self, sources: BTreeSet<SourceId>) {
        self.text_watched = sources;
        self.sync_text_on_air();
    }

    /// The problem a text source has now, file problems first; a note
    /// (`TextProblem::FontMissing`) when that is all.
    pub fn text_problem(&self, source: SourceId) -> Option<TextProblem> {
        self.text_problems
            .get(&(source, ProblemSlot::File))
            .or_else(|| self.text_problems.get(&(source, ProblemSlot::Render)))
            .cloned()
    }

    /// The installed font families (ADR-0129 decision 7), from the worker's cache. The
    /// first call starts the worker (it stops again when idle), so it never blocks:
    /// `NotReady` until the first list exists, `Unavailable` with no text renderer.
    pub fn text_fonts(&mut self, sources: &SourceTypes) -> TextFonts {
        if sources.text_renderers().is_empty() {
            return TextFonts::Unavailable;
        }
        let clock = self.engine.clock();
        match text_worker(
            &mut self.text,
            &self.text_io,
            clock,
            sources,
            &self.text_live,
        )
        .families()
        {
            rbs_sources::text_worker::Families::Ready(list) => TextFonts::Ready(list),
            _ => TextFonts::NotReady,
        }
    }

    /// True when every text that entered the on-air set since the last update has its
    /// new picture uploaded. A host switching scenes waits for this for at most two
    /// render ticks (ADR-0129 decision 7).
    pub fn text_ready(&mut self) -> bool {
        let entries = &self.entries;
        self.text_entering.retain(|(source, request)| {
            let uploaded = entries.iter().find(|e| e.source == *source).and_then(|e| {
                match &e.instance.as_ref()?.watch {
                    Watch::Text(stats) => Some(stats.uploaded_request.load(Ordering::Acquire)),
                    _ => None,
                }
            });
            uploaded.is_some_and(|u| u < *request)
        });
        self.text_entering.is_empty()
    }

    /// Starts, pauses or resets the countdown (by duration) or stopwatch `source`
    /// (ADR-0129 decision 11): live state, not the document. Returns its new state.
    pub fn text_timer(
        &mut self,
        source: SourceId,
        action: TimerAction,
    ) -> Result<TextTimer, TimerRefused> {
        let (kind, length) = self.timer_kind(source)?;
        let now = self.engine.clock().now();
        let run = self
            .text_live
            .timers
            .get(&source)
            .copied()
            .unwrap_or_default();
        let run = match action {
            TimerAction::Start if run.since.is_some() => run,
            TimerAction::Start => {
                let done = length.is_some_and(|l| run.value >= l);
                RunTime {
                    value: if done { Duration::ZERO } else { run.value },
                    since: Some(now),
                }
            }
            TimerAction::Pause => run.paused(now),
            TimerAction::Reset => RunTime::default(),
        };
        if run == RunTime::default() {
            self.text_live.timers.remove(&source);
        } else {
            self.text_live.timers.insert(source, run);
        }
        if let Some(worker) = self.text.as_mut() {
            worker.set_live(&self.text_live);
        }
        Ok(TextTimer {
            source,
            kind,
            running: run.since.is_some(),
            value: run.at(now),
        })
    }

    /// `Countdown` or `Stopwatch` when `source` is a timer `text.timer` can run.
    pub fn text_timer_kind(&self, source: SourceId) -> Option<TextKind> {
        self.timer_kind(source).ok().map(|(kind, _)| kind)
    }

    /// The kind of a timer source and a countdown's length.
    pub(super) fn timer_kind(
        &self,
        source: SourceId,
    ) -> Result<(TextKind, Option<Duration>), TimerRefused> {
        let s = self
            .collection
            .source(source)
            .ok_or(TimerRefused::NotFound)?;
        if s.type_id.as_str() != rbs_sources::types::TEXT_SOURCE {
            return Err(TimerRefused::NotATimer);
        }
        let (t, _) = rbs_sources::text::read_text_lenient(&s.settings);
        match t.kind {
            TextKind::Stopwatch => Ok((TextKind::Stopwatch, None)),
            TextKind::Countdown if t.target.is_none() => Ok((
                TextKind::Countdown,
                Some(Duration::from_millis(t.duration_ms.unwrap_or(0))),
            )),
            _ => Err(TimerRefused::NotATimer),
        }
    }

    /// Every timer that is not zero and stopped, with its value now, for saving and for
    /// carrying across a studio restart. Timers of sources that are no longer timers
    /// are left out.
    pub fn text_timers(&self) -> Vec<TextTimer> {
        let now = self.engine.clock().now();
        self.text_live
            .timers
            .iter()
            .filter_map(|(source, run)| {
                let (kind, _) = self.timer_kind(*source).ok()?;
                Some(TextTimer {
                    source: *source,
                    kind,
                    running: run.since.is_some(),
                    value: run.at(now),
                })
            })
            .collect()
    }

    /// Sets the timers (a restored file, or the timers of the studio this one
    /// replaces): a running one runs on from its value now.
    pub fn set_text_timers(&mut self, timers: &[TextTimer]) {
        let now = self.engine.clock().now();
        self.text_live.timers = timers
            .iter()
            .map(|t| {
                (
                    t.source,
                    RunTime {
                        value: t.value,
                        since: t.running.then_some(now),
                    },
                )
            })
            .collect();
        if let Some(worker) = self.text.as_mut() {
            worker.set_live(&self.text_live);
        }
    }

    /// What `recording_time`, `stream_time` and `{scene}` show: how long the main
    /// canvas's main recording and stream have run on this studio's master clock
    /// (`None` while stopped, not running while paused) and its program scene's name.
    /// Cheap when nothing changed; the host calls it every loop.
    pub fn set_text_outputs(
        &mut self,
        scene: &str,
        recording: Option<RunTime>,
        stream: Option<RunTime>,
    ) {
        if self.text_live.scene != scene {
            scene.clone_into(&mut self.text_live.scene);
        }
        self.text_live.recording = recording;
        self.text_live.stream = stream;
    }

    /// The language of weekday names in clocks.
    pub fn set_text_language(&mut self, language: Language) {
        self.text_live.language = language;
    }

    /// Prepares a change of `canvas`'s program to `scene` (ADR-0129 decision 7): the
    /// texts it places that are not on air yet (hidden items, nested and global scenes
    /// included) join the on-air set and get a new picture now, before the change.
    /// True when the host should hold the change back until [`Studio::text_due`]
    /// says it may go; false (nothing to wait for) costs one set walk.
    pub fn text_prepare(&mut self, canvas: CanvasId, scene: SceneId) -> bool {
        let Some(worker) = self.text.as_mut() else {
            return false;
        };
        let mut added = false;
        for source in self.collection.placed_sources(canvas, scene) {
            if !self.text_attached.contains(&source) || !self.text_on_air.insert(source) {
                continue;
            }
            added = true;
            if let Some(request) = worker.refresh(source) {
                self.text_entering.push((source, request));
            }
        }
        if added {
            worker.set_on_air(self.text_on_air.clone());
        }
        if self.text_ready() {
            self.text_wait = None;
            return false;
        }
        self.text_wait = Some(self.render_ticks());
        true
    }

    /// Whether a change held back by [`Studio::text_prepare`] may go now: when every
    /// entering text is uploaded, or after [`TEXT_WAIT_TICKS`] render ticks (then
    /// counted in [`Studio::text_late`]).
    pub fn text_due(&mut self) -> TextDue {
        if self.text_ready() {
            self.text_wait = None;
            return TextDue::Ready;
        }
        let since = *self.text_wait.get_or_insert(self.render_ticks());
        if self.render_ticks() < since + TEXT_WAIT_TICKS {
            return TextDue::Wait;
        }
        // The late texts are composed at their last picture until theirs is uploaded.
        self.text_wait = None;
        self.text_entering.clear();
        self.text_late += 1;
        TextDue::Late
    }

    /// Scene changes that went ahead before an entering text was uploaded.
    pub fn text_late(&self) -> u64 {
        self.text_late
    }

    pub(super) fn render_ticks(&self) -> u64 {
        self.render_worker.as_ref().map_or(0, |w| w.ticks())
    }

    /// Texts whose node runs no more are detached from the worker; the on-air set is
    /// recomputed.
    pub(super) fn sync_text(&mut self) {
        self.sync_keys();
        let Some(worker) = self.text.as_mut() else {
            return;
        };
        let live: BTreeSet<SourceId> = self
            .entries
            .iter()
            .filter(|e| matches!(e.instance.as_ref().map(|i| &i.watch), Some(Watch::Text(_))))
            .map(|e| e.source)
            .collect();
        for gone in self.text_attached.difference(&live) {
            worker.detach(*gone);
            self.text_problems.retain(|(s, _), _| s != gone);
        }
        self.text_attached = live;
        self.sync_text_on_air();
    }

    pub(super) fn sync_text_on_air(&mut self) {
        let Some(worker) = self.text.as_mut() else {
            return;
        };
        let holds = self.hold_scenes.values().map(|h| h.scene());
        // Separate picture tracks of a running take stay current too.
        let tracks = self
            .collection
            .sources()
            .filter(|s| !self.outputs.running.is_empty() && s.record_separately.video)
            .map(|s| s.id);
        let set = rbs_sources::text::text_on_air(
            &self.collection,
            holds,
            tracks.chain(self.text_watched.iter().copied()),
        );
        for entering in set.difference(&self.text_on_air) {
            if let Some(request) = worker.refresh(*entering) {
                self.text_entering.push((*entering, request));
            }
        }
        worker.set_on_air(set.clone());
        self.text_on_air = set;
    }

    /// The text worker's control tick and its problems.
    pub(super) fn service_text(&mut self) {
        self.service_keys();
        let Some(worker) = self.text.as_mut() else {
            return;
        };
        worker.set_live(&self.text_live);
        worker.tick();
        for (source, slot, problem) in worker.take_problems() {
            match problem {
                Some(p) => {
                    self.text_problems.insert((source, slot), p);
                }
                None => {
                    self.text_problems.remove(&(source, slot));
                }
            }
        }
    }
}
