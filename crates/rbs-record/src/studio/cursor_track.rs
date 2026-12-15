//! The studio's part of the cursor track (ADR-0247 decisions 3 and 6): one input
//! subscription and one writer thread per main-canvas recording, the placement
//! snapshot rebuilt from `flatten` whenever the layout changes, and the mapping
//! switches kept on for the scheduled sources while it records. Control thread only.

use rbs_cursor::Header;
use rbs_input::{EventMask, InputError, Permission};
use rbs_sources::SourceTypes;

use super::Studio;
use crate::cursor_track::placement::{Geometry, LayerSource, SharedPlacement, Snapshot};
use crate::cursor_track::run::{RunningTrack, TrackPaths};
use crate::cursor_track::{CursorTrackError, CursorTrackStart};

/// A running cursor track and the snapshot its thread reads.
pub(super) struct CursorRun {
    track: RunningTrack,
    placement: SharedPlacement,
    output: (u32, u32),
    animating: bool,
}

impl Studio {
    /// Starts the cursor track of the main recording described by `start`: opens one
    /// input subscription (`POINTER | BUTTONS`, and `WHEEL` where offered), creates the cursor file and
    /// starts its thread. Answers the cursor file's name for the manifest's `cursor`
    /// key. Nothing is started on an error, and the take goes on without the track.
    pub fn start_cursor_track(
        &mut self,
        sources: &SourceTypes,
        start: &CursorTrackStart,
    ) -> Result<String, CursorTrackError> {
        if self.cursor.is_some() {
            return Err(CursorTrackError::Running);
        }
        let monitor = sources.input().ok_or(CursorTrackError::Unsupported)?;
        if !sources.serves().contains(rbs_filters::Needs::POINTER) {
            return Err(CursorTrackError::Unsupported);
        }
        if monitor.permission() == Permission::Denied {
            return Err(CursorTrackError::Permission);
        }
        // The wheel only where the backend offers it: positions and clicks are the track.
        let wheel = matches!(
            monitor.capabilities().get(&rbs_input::caps::WHEEL),
            Some(rbs_core::capability::CapabilityValue::Flag(true))
        );
        let mut mask = EventMask::POINTER | EventMask::BUTTONS;
        if wheel {
            mask = mask | EventMask::WHEEL;
        }
        let subscription = monitor.subscribe(mask).map_err(|e| match e {
            InputError::PermissionDenied => CursorTrackError::Permission,
            InputError::Busy => CursorTrackError::Busy,
            _ => CursorTrackError::Unsupported,
        })?;
        let output =
            super::output_size::resolve_output_size(start.output, self.size).unwrap_or(self.size);
        let paths = TrackPaths::beside(&start.master);
        let header = Header {
            canvas: "main".to_owned(),
            size: [output.0, output.1],
            frame_duration: {
                let rate = self.fps.per_second();
                format!("{}/{}", rate.den(), rate.num())
            },
        };
        let placement = SharedPlacement::new(self.fps.frame_duration());
        placement.set(self.cursor_snapshot(output));
        let track = RunningTrack::start(
            &paths,
            &header,
            start.t0,
            self.engine.clock(),
            monitor.clone(),
            subscription,
            std::sync::Arc::new(placement.clone()),
        )
        .map_err(CursorTrackError::Io)?;
        self.cursor = Some(CursorRun {
            track,
            placement,
            output,
            animating: self.cursor_animating(),
        });
        self.set_mapping_switches();
        Ok(paths.file_name())
    }

    /// Stops the cursor track after its last lines, if one runs; the mapping switches
    /// fall back to the pointer filters alone.
    pub fn stop_cursor_track(&mut self) -> bool {
        let Some(run) = self.cursor.take() else {
            return false;
        };
        run.track.stop();
        self.set_mapping_switches();
        true
    }

    /// Whether a cursor track records.
    pub fn cursor_track_running(&self) -> bool {
        self.cursor.is_some()
    }

    /// The main canvas's program scene as the compositor draws it, with every bound
    /// source's mapping cell (an adapter that publishes no mapping leaves its cell
    /// empty, so its layer only covers what is under it).
    fn cursor_snapshot(&self, output: (u32, u32)) -> Snapshot {
        let canvas = self.settings.canvas;
        let layers = self
            .collection
            .canvas(canvas)
            .and_then(|c| c.program)
            .and_then(|program| self.collection.flatten(canvas, program).ok())
            .unwrap_or_default();
        let moves_pixels = |source| {
            self.collection.source(source).is_some_and(|s| {
                s.filters.iter().any(|f| {
                    f.enabled
                        && rbs_filters::registry()
                            .find(f.type_id.as_str())
                            .is_some_and(|t| t.moves_pixels())
                })
            })
        };
        let rows = layers.iter().map(|l| {
            let source = self
                .entries
                .iter()
                .find(|e| e.source == l.source)
                .map(|e| LayerSource {
                    cell: e.mapping.cell.clone(),
                    moves_pixels: moves_pixels(l.source),
                });
            (Geometry::of(l), source)
        });
        let animating = self.cursor_animating();
        Snapshot::new(
            rows,
            [self.size.0, self.size.1],
            [output.0, output.1],
            animating,
        )
    }

    /// Rebuilds the cursor track's placement snapshot after a change of the scene,
    /// layout, a source's area or a filter; nothing while no track records.
    pub(super) fn refresh_cursor_placement(&self) {
        if let Some(run) = &self.cursor {
            run.placement.set(self.cursor_snapshot(run.output));
        }
    }

    /// A transition or glide of the main canvas runs.
    fn cursor_animating(&self) -> bool {
        self.glide_running(self.settings.canvas) || self.transition_running(self.settings.canvas)
    }

    /// Keeps the snapshot's animating flag in step with transitions and glides, from
    /// each service; one flag compare while a track records, nothing otherwise.
    pub(super) fn note_cursor_animation(&mut self) {
        let animating = self.cursor_animating();
        if let Some(run) = self.cursor.as_mut()
            && run.animating != animating
        {
            run.animating = animating;
            run.placement.set_animating(animating);
        }
    }

    /// Whether the cursor track keeps `scheduled` sources' mapping switches on
    /// (ADR-0247 decision 6).
    pub(super) fn cursor_wants_mapping(&self, scheduled: bool) -> bool {
        scheduled && self.cursor.is_some()
    }
}
