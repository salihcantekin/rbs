//! Problems while recording or streaming, by cause (ADR-0237).
//!
//! [`ProblemWatch`] is pure: the host steps it once a second beside the protection
//! guard (ADR-0090), only while a recording or stream runs, with the guard's alerts,
//! the outputs' counters, the stream destinations and the failed on-air sources. It
//! says what is wrong now, which problems are new (told once with the error notice)
//! and, at the end of the take, how many there were.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;

use super::SourceId;
use rbs_core::time::Timestamp;
use rbs_record::protection::{AlertKind, Level};
use rbs_ui::text::Message;

use super::{DestinationState, OutputCanvas};

/// How long a destination may stay `Reconnecting`, and a source failed, before it is a
/// problem: the guard's `lag_seconds` (ADR-0237 decisions 3 and 4).
pub const PROBLEM_HOLD: Duration = Duration::from_secs(3);
/// How long a destination may stay `Connecting` before it "cannot reach its server".
pub const NEVER_CONNECTED_AFTER: Duration = Duration::from_secs(10);
/// How long a problem stays listed after it appeared, so the strip does not flap.
pub const STRIP_HOLD: Duration = Duration::from_secs(10);
/// Readings kept per output for the cause of a lag: the guard's window plus one.
const CAUSE_READINGS: usize = 4;

/// Why an output loses frames (ADR-0237 decision 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LossCause {
    /// The encoder fell behind (`encoder_skipped + encoder_drops`).
    Encoder,
    /// The picture could not be handed to the encoder (`export_drops`).
    Gpu,
    /// The connection was slow or down (`transport_drops`).
    Network,
}

/// How bad a problem is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProblemLevel {
    /// Something loses quality.
    Warning,
    /// Something is lost or about to be.
    Critical,
}

/// What a problem is about, and so what its button does (ADR-0237 decision 7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProblemKind {
    /// An output loses frames.
    Lag {
        /// A stream, else a recording.
        stream: bool,
        /// Why.
        cause: LossCause,
    },
    /// The render worker is late.
    Render,
    /// The audio worker is late.
    Audio,
    /// System memory is low.
    Memory,
    /// A recording's disk is filling.
    Disk,
    /// A stream destination is reconnecting or never reached its server.
    Connection,
    /// A stream destination stopped while the others go on.
    DestinationFailed,
    /// A source on air stopped working.
    Source(SourceId),
}

/// One problem as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// What it is about.
    pub kind: ProblemKind,
    /// How bad.
    pub level: ProblemLevel,
    /// The canvas whose picture panel shows it.
    pub canvas: OutputCanvas,
    /// The sentence.
    pub text: Message,
}

/// A running output: its canvas, and whether it is the stream (else the recording).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OutputKey {
    /// Its canvas.
    pub canvas: OutputCanvas,
    /// The stream, else the recording.
    pub stream: bool,
}

/// One guard alert, with its output named by canvas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchAlert {
    /// What it is about.
    pub kind: AlertKind,
    /// How bad.
    pub level: Level,
    /// The output, for a lag.
    pub output: Option<OutputKey>,
    /// The guard's sentence.
    pub text: Message,
}

/// One running output, as the watch reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchedOutput {
    /// The output.
    pub key: OutputKey,
    /// Which output holds that place now: a new value (a stream's anchor destination
    /// failed and the next one carries on) starts a fresh window (ADR-0237 decision 2).
    pub run: u64,
    /// `encoder_skipped + encoder_drops`.
    pub encoder: u64,
    /// `export_drops`.
    pub gpu: u64,
    /// `transport_drops` (all running destinations of a stream; 0 for a recording).
    pub network: u64,
}

/// One destination of a running stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchedDestination {
    /// Its stream's canvas.
    pub canvas: OutputCanvas,
    /// Its id in the profile.
    pub id: u32,
    /// Its name, as notices show it.
    pub name: String,
    /// Where it stands.
    pub state: DestinationState,
}

/// A source on air that is visible or heard, Active and failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedSource {
    /// The source.
    pub id: SourceId,
    /// Its name.
    pub name: String,
}

/// What the watch is told each step.
#[derive(Debug, Clone, Default)]
pub struct WatchSample {
    /// The guard's alerts after its step.
    pub alerts: Vec<WatchAlert>,
    /// Every running recording and stream output.
    pub outputs: Vec<WatchedOutput>,
    /// Every destination of every running stream.
    pub destinations: Vec<WatchedDestination>,
    /// Failed sources on the main canvas's on-air scene and the global scene.
    pub failed_sources: Vec<FailedSource>,
}

/// What one step found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WatchStep {
    /// Every problem now, most severe first.
    pub problems: Vec<Problem>,
    /// Problems seen for the first time in this take, to tell once.
    pub new: Vec<Problem>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Lag(OutputKey),
    Render,
    Audio,
    Memory,
    Disk,
    Connection(OutputCanvas, u32),
    DestinationFailed(OutputCanvas, u32),
    Source(SourceId),
}

/// The problems of one take (ADR-0237). Make one when a take starts; drop it when the
/// last output ended, after [`ProblemWatch::summary`].
#[derive(Debug, Default)]
pub struct ProblemWatch {
    /// Each output's run and last readings, oldest first.
    readings: BTreeMap<OutputKey, (u64, VecDeque<[u64; 3]>)>,
    /// Each lagging output's cause, kept while its window shows no growth.
    causes: BTreeMap<OutputKey, LossCause>,
    /// When each destination entered its current state.
    destinations: BTreeMap<(OutputCanvas, u32), (DestinationState, Timestamp)>,
    /// When each failed source was first seen failed.
    sources: BTreeMap<SourceId, Timestamp>,
    /// Problems listed now, with when they appeared and their last value.
    listed: BTreeMap<Key, (Timestamp, Problem)>,
    /// Every problem told this take.
    seen: BTreeSet<Key>,
    /// The first problem's sentence.
    first: Option<Message>,
}

impl ProblemWatch {
    /// A watch with nothing seen.
    pub fn new() -> Self {
        Self::default()
    }

    /// One step at `now`.
    pub fn step(&mut self, now: Timestamp, s: &WatchSample) -> WatchStep {
        self.read_outputs(s);
        let mut found: BTreeMap<Key, Problem> = BTreeMap::new();
        for a in &s.alerts {
            if let Some((key, p)) = self.of_alert(a) {
                found.insert(key, p);
            }
        }
        self.read_destinations(now, s, &mut found);
        self.read_sources(now, s, &mut found);
        // A stream that lost its connection loses frames for that reason: one problem.
        let lost: BTreeSet<OutputCanvas> = found
            .iter()
            .filter(|(k, _)| matches!(k, Key::Connection(..)))
            .map(|(_, p)| p.canvas)
            .collect();
        found.retain(|_, p| {
            !(matches!(
                p.kind,
                ProblemKind::Lag {
                    stream: true,
                    cause: LossCause::Network
                }
            ) && lost.contains(&p.canvas))
        });
        let mut new = Vec::new();
        for (key, p) in &found {
            if self.seen.insert(key.clone()) {
                new.push(p.clone());
                if self.first.is_none() {
                    self.first = Some(p.text.clone());
                }
            }
        }
        // Kept: found now, or appeared less than `STRIP_HOLD` ago.
        let mut listed = BTreeMap::new();
        for (key, p) in found {
            let since = self.listed.get(&key).map_or(now, |(t, _)| *t);
            listed.insert(key, (since, p));
        }
        for (key, (since, p)) in std::mem::take(&mut self.listed) {
            // A lag of an output that ended is not held: it no longer loses frames.
            let gone = matches!(&key, Key::Lag(k) if !s.outputs.iter().any(|o| o.key == *k));
            if !gone && !listed.contains_key(&key) && now.saturating_since(since) < STRIP_HOLD {
                listed.insert(key, (since, p));
            }
        }
        self.listed = listed;
        let mut problems: Vec<Problem> = self.listed.values().map(|(_, p)| p.clone()).collect();
        problems.sort_by_key(|p| std::cmp::Reverse(p.level));
        new.sort_by_key(|p| std::cmp::Reverse(p.level));
        WatchStep { problems, new }
    }

    /// How many problems this take had and the first one's sentence; `None` when it had
    /// none (ADR-0237 decision 10).
    pub fn summary(&self) -> Option<Message> {
        let first = self.first.clone()?;
        Some(Message::problem_take_summary(self.seen.len() as u64, first))
    }

    fn read_outputs(&mut self, s: &WatchSample) {
        self.readings
            .retain(|k, _| s.outputs.iter().any(|o| o.key == *k));
        self.causes
            .retain(|k, _| s.outputs.iter().any(|o| o.key == *k));
        for o in &s.outputs {
            let (run, r) = self
                .readings
                .entry(o.key)
                .or_insert((o.run, VecDeque::new()));
            if *run != o.run {
                *run = o.run;
                r.clear();
                self.causes.remove(&o.key);
            }
            r.push_back([o.encoder, o.gpu, o.network]);
            while r.len() > CAUSE_READINGS {
                r.pop_front();
            }
        }
    }

    /// The cause of `id`'s lag: the counter that grew most over the window.
    fn cause(&mut self, id: OutputKey) -> LossCause {
        let stream = id.stream;
        let grown = self.readings.get(&id).and_then(|(_, r)| {
            let first = r.front()?;
            let last = r.back()?;
            let g = |i: usize| last[i].saturating_sub(first[i]);
            let mut best: Option<(u64, LossCause)> = None;
            for (i, c) in [LossCause::Encoder, LossCause::Gpu, LossCause::Network]
                .into_iter()
                .enumerate()
            {
                if c == LossCause::Network && !stream {
                    continue;
                }
                let n = g(i);
                if n > 0 && best.is_none_or(|(b, _)| n > b) {
                    best = Some((n, c));
                }
            }
            best.map(|(_, c)| c)
        });
        let cause = grown
            .or_else(|| self.causes.get(&id).copied())
            .unwrap_or(LossCause::Encoder);
        self.causes.insert(id, cause);
        cause
    }

    fn of_alert(&mut self, a: &WatchAlert) -> Option<(Key, Problem)> {
        let warn = |kind, text| Problem {
            kind,
            level: if a.level >= Level::Critical {
                ProblemLevel::Critical
            } else {
                ProblemLevel::Warning
            },
            canvas: OutputCanvas::Main,
            text,
        };
        if a.level < Level::Warning {
            return None;
        }
        let why = || a.text.clone();
        Some(match a.kind {
            AlertKind::Lag => {
                let o = a.output?;
                let cause = self.cause(o);
                let mut p = warn(
                    ProblemKind::Lag {
                        stream: o.stream,
                        cause,
                    },
                    lag_text(o.stream, cause),
                );
                p.canvas = o.canvas;
                (Key::Lag(o), p)
            }
            AlertKind::Render => (Key::Render, warn(ProblemKind::Render, why())),
            AlertKind::Audio => (Key::Audio, warn(ProblemKind::Audio, why())),
            AlertKind::Memory => {
                let mut p = warn(ProblemKind::Memory, why());
                p.level = ProblemLevel::Warning;
                (Key::Memory, p)
            }
            AlertKind::Disk => (Key::Disk, warn(ProblemKind::Disk, why())),
        })
    }

    fn read_destinations(
        &mut self,
        now: Timestamp,
        s: &WatchSample,
        found: &mut BTreeMap<Key, Problem>,
    ) {
        self.destinations
            .retain(|k, _| s.destinations.iter().any(|d| (d.canvas, d.id) == *k));
        for d in &s.destinations {
            let k = (d.canvas, d.id);
            let since = match self.destinations.get(&k) {
                Some((state, t)) if *state == d.state => *t,
                _ => {
                    self.destinations.insert(k, (d.state, now));
                    now
                }
            };
            let held = now.saturating_since(since);
            let problem = |kind, text| Problem {
                kind,
                level: ProblemLevel::Critical,
                canvas: d.canvas,
                text,
            };
            match d.state {
                DestinationState::Reconnecting if held >= PROBLEM_HOLD => {
                    found.insert(
                        Key::Connection(d.canvas, d.id),
                        problem(
                            ProblemKind::Connection,
                            Message::problem_connection_lost(d.name.as_str()),
                        ),
                    );
                }
                DestinationState::Connecting if held >= NEVER_CONNECTED_AFTER => {
                    found.insert(
                        Key::Connection(d.canvas, d.id),
                        problem(
                            ProblemKind::Connection,
                            Message::problem_never_connected(d.name.as_str()),
                        ),
                    );
                }
                DestinationState::Failed => {
                    found.insert(
                        Key::DestinationFailed(d.canvas, d.id),
                        problem(
                            ProblemKind::DestinationFailed,
                            Message::problem_destination_failed(d.name.as_str()),
                        ),
                    );
                }
                _ => {}
            }
        }
    }

    fn read_sources(
        &mut self,
        now: Timestamp,
        s: &WatchSample,
        found: &mut BTreeMap<Key, Problem>,
    ) {
        self.sources
            .retain(|id, _| s.failed_sources.iter().any(|f| f.id == *id));
        for f in &s.failed_sources {
            let since = *self.sources.entry(f.id).or_insert(now);
            if now.saturating_since(since) >= PROBLEM_HOLD {
                found.insert(
                    Key::Source(f.id),
                    Problem {
                        kind: ProblemKind::Source(f.id),
                        level: ProblemLevel::Warning,
                        canvas: OutputCanvas::Main,
                        text: Message::problem_source_failed(f.name.as_str()),
                    },
                );
            }
        }
    }
}

/// The sentence of a lag by cause.
fn lag_text(stream: bool, cause: LossCause) -> Message {
    match (stream, cause) {
        (false, LossCause::Gpu) => Message::problem_recording_gpu(),
        (true, LossCause::Gpu) => Message::problem_stream_gpu(),
        (true, LossCause::Network) => Message::problem_stream_network(),
        (false, _) => Message::problem_recording_encoder(),
        (true, LossCause::Encoder) => Message::problem_stream_encoder(),
    }
}

#[cfg(test)]
#[path = "problems_tests.rs"]
mod tests;
