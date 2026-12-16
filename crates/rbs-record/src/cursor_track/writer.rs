//! The cursor track's writer (ADR-0247 decisions 5 to 7): turns the input
//! subscription's pointer history and events into cursor file lines. Pure of threads
//! and files, so every rule is tested with a fake input, placement and clock; the
//! thread in [`super::run`] only calls [`Track::tick`] every 8 ms.
//!
//! Each tick samples the pointer on a 4 ms grid (`pointer_at` per grid time, so
//! 1000 Hz motion is thinned to 250 Hz) and writes a position only when it or `v`
//! changed. Grid times are one grid step behind the tick's time, so samples that
//! arrive a little late are still in the history. Clicks and wheel turns are written
//! in time order between the positions. Lost samples (the history no longer holds the
//! grid time) and dropped events become `gap` lines. The cursor shape and the OS's
//! hidden state are read after activity, at most 30 times a second.

use std::collections::{HashMap, VecDeque};
use std::io::{self, Write};
use std::time::Duration;

use rbs_core::time::Timestamp;
use rbs_cursor::{Header, Line, Position, ShapeDef, round_px};
use rbs_input::{CursorShape, DesktopPoint, InputEvent, InputReader, PointerSample, TimedEvent};

/// The sampling grid (250 Hz).
pub(crate) const GRID: Duration = Duration::from_millis(4);
/// How often the thread wakes.
pub(crate) const WAKE: Duration = Duration::from_millis(8);
/// The shortest time between two shape reads (30 a second).
pub(crate) const SHAPE_EVERY: Duration = Duration::from_millis(33);
/// The longest time between two flushes.
pub(crate) const FLUSH_EVERY: Duration = Duration::from_secs(1);

/// What the writer reads from the input subscription; [`InputReader`] in RBS.
pub(crate) trait PointerInput {
    fn next_event(&mut self) -> Option<TimedEvent>;
    fn pointer_at(&self, time: Timestamp) -> Option<PointerSample>;
    fn latest_pointer(&self) -> Option<PointerSample>;
    fn dropped(&self) -> u64;
}

impl PointerInput for InputReader {
    fn next_event(&mut self) -> Option<TimedEvent> {
        InputReader::next_event(self)
    }
    fn pointer_at(&self, time: Timestamp) -> Option<PointerSample> {
        InputReader::pointer_at(self, time)
    }
    fn latest_pointer(&self) -> Option<PointerSample> {
        InputReader::latest_pointer(self)
    }
    fn dropped(&self) -> u64 {
        InputReader::dropped(self)
    }
}

/// The cursor's look; the input monitor in RBS.
pub(crate) trait CursorLook {
    fn key(&self) -> Option<u64>;
    fn shape(&self) -> Option<CursorShape>;
    fn hidden(&self) -> Option<bool>;
}

impl CursorLook for rbs_input::InputMonitor {
    fn key(&self) -> Option<u64> {
        self.current_cursor_key()
    }
    fn shape(&self) -> Option<CursorShape> {
        self.current_cursor()
    }
    fn hidden(&self) -> Option<bool> {
        self.cursor_hidden()
    }
}

/// Where a desktop point lands in the master (decision 3).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placed {
    /// Master pixels, when the point maps through some layer; `None` keeps the last.
    pub at: Option<[f64; 2]>,
    /// Whether the cursor is to be drawn there.
    pub v: bool,
}

impl Placed {
    /// A point that maps nowhere.
    pub const NOWHERE: Placed = Placed { at: None, v: false };
}

/// Desktop point to master pixels (the placement snapshot in RBS).
pub(crate) trait Place {
    fn place(&self, at: DesktopPoint, time: Timestamp) -> Placed;
}

/// Saves a new shape's PNG and answers its file name.
pub(crate) trait ShapeStore {
    fn save(&mut self, id: &str, shape: &CursorShape) -> io::Result<String>;
}

/// Counts for the stop log line (never event contents).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TrackStats {
    pub lines: u64,
    pub gaps: u64,
    pub shapes: u64,
    /// Position lines the layer draws (`v` true) and does not (`v` false: outside
    /// the picture, covered, stale mapping); with `hidden`, what tells an empty layer
    /// apart after its cursor file is gone (ADR-0255).
    pub shown: u64,
    pub not_shown: u64,
    /// Times the OS reported the cursor hidden.
    pub hidden: u64,
}

/// One recording's cursor track.
pub(crate) struct Track<W: Write, S: ShapeStore> {
    out: rbs_cursor::Writer<W>,
    store: S,
    t0: Timestamp,
    next_grid: Timestamp,
    pending: VecDeque<TimedEvent>,
    last: Option<Position>,
    last_xy: [f64; 2],
    shape_ids: HashMap<u64, String>,
    shape_key: Option<u64>,
    next_look: Timestamp,
    hidden: Option<bool>,
    dropped_seen: u64,
    gap: Option<(u64, u64)>,
    last_flush: Timestamp,
    active: bool,
    stats: TrackStats,
}

impl<W: Write, S: ShapeStore> Track<W, S> {
    /// A track whose times count from `t0` (the manifest's), sampling from `start`.
    pub(crate) fn new(
        out: W,
        header: &Header,
        store: S,
        t0: Timestamp,
        start: Timestamp,
    ) -> io::Result<Self> {
        Ok(Self {
            out: rbs_cursor::Writer::new(out, header)?,
            store,
            t0,
            next_grid: start,
            pending: VecDeque::new(),
            last: None,
            last_xy: [0.0, 0.0],
            shape_ids: HashMap::new(),
            shape_key: None,
            next_look: start,
            hidden: None,
            dropped_seen: 0,
            gap: None,
            last_flush: start,
            active: true,
            stats: TrackStats {
                lines: 1,
                ..TrackStats::default()
            },
        })
    }

    #[cfg(test)]
    pub(crate) fn stats(&self) -> TrackStats {
        self.stats
    }

    fn t(&self, time: Timestamp) -> u64 {
        time.as_nanos().saturating_sub(self.t0.as_nanos())
    }

    fn write(&mut self, line: &Line) -> io::Result<()> {
        self.stats.lines += 1;
        self.out.line(line)
    }

    fn position(&mut self, at: DesktopPoint, time: Timestamp, place: &impl Place) -> Position {
        let placed = place.place(at, time);
        if let Some([x, y]) = placed.at {
            self.last_xy = [round_px(x), round_px(y)];
        }
        Position {
            x: self.last_xy[0],
            y: self.last_xy[1],
            v: placed.v,
        }
    }

    fn end_gap(&mut self) -> io::Result<()> {
        if let Some((t, n)) = self.gap.take() {
            self.stats.gaps += n;
            self.write(&Line::Gap { t, n })?;
        }
        Ok(())
    }

    fn event(&mut self, e: TimedEvent, place: &impl Place) -> io::Result<()> {
        let t = self.t(e.time);
        let line = match e.event {
            InputEvent::ButtonDown { button, at } => button_of(button).map(|button| Line::Down {
                t,
                button,
                at: self.position(at, e.time, place),
            }),
            InputEvent::ButtonUp { button, at } => button_of(button).map(|button| Line::Up {
                t,
                button,
                at: self.position(at, e.time, place),
            }),
            InputEvent::Wheel { at, dx, dy } => Some(Line::Wheel {
                t,
                delta: [dx, dy],
                at: self.position(at, e.time, place),
            }),
            _ => None,
        };
        if let Some(line) = line {
            self.active = true;
            self.write(&line)?;
        }
        Ok(())
    }

    fn sample(
        &mut self,
        g: Timestamp,
        input: &impl PointerInput,
        place: &impl Place,
    ) -> io::Result<()> {
        match input.pointer_at(g) {
            Some(sample) => {
                self.end_gap()?;
                let at = self.position(sample.at, g, place);
                if self.last != Some(at) {
                    self.last = Some(at);
                    self.active = true;
                    let t = self.t(g);
                    if at.v {
                        self.stats.shown += 1;
                    } else {
                        self.stats.not_shown += 1;
                    }
                    self.write(&Line::Move { t, at })?;
                }
            }
            None if input.latest_pointer().is_some_and(|p| p.time > g) => {
                let t = self.t(g);
                let (start, n) = self.gap.unwrap_or((t, 0));
                self.gap = Some((start, n + 1));
            }
            None => {}
        }
        Ok(())
    }

    fn look(&mut self, now: Timestamp, t: u64, look: &impl CursorLook) -> io::Result<()> {
        if !self.active || now < self.next_look {
            return Ok(());
        }
        self.active = false;
        self.next_look = now + SHAPE_EVERY;
        if let Some(hidden) = look.hidden()
            && self.hidden != Some(hidden)
        {
            self.hidden = Some(hidden);
            self.stats.hidden += u64::from(hidden);
            self.write(&Line::Hidden { t, hidden })?;
        }
        let Some(key) = look.key() else {
            return Ok(());
        };
        if self.shape_key == Some(key) {
            return Ok(());
        }
        let id = match self.shape_ids.get(&key) {
            Some(id) => id.clone(),
            None => {
                let Some(shape) = look.shape().filter(CursorShape::is_well_formed) else {
                    return Ok(());
                };
                let id = format!("s{}", self.shape_ids.len() + 1);
                let png = self.store.save(&id, &shape)?;
                self.write(&Line::ShapeDef(ShapeDef {
                    id: id.clone(),
                    png,
                    size: shape.size_pt,
                    hot: shape.hot_pt,
                    scale: shape.scale,
                    name: shape.name.map(str::to_owned),
                    invert: shape.invert,
                }))?;
                self.stats.shapes += 1;
                // The image's own key: on macOS it is the image hash, which can differ
                // from the key asked a moment earlier if the shape just changed.
                self.shape_ids.insert(shape.key, id.clone());
                self.shape_ids.entry(key).or_insert_with(|| id.clone());
                id
            }
        };
        self.shape_key = Some(key);
        self.write(&Line::Shape { t, id })
    }

    /// Writes everything up to one grid step before `now`.
    pub(crate) fn tick(
        &mut self,
        now: Timestamp,
        input: &mut impl PointerInput,
        look: &impl CursorLook,
        place: &impl Place,
    ) -> io::Result<()> {
        while let Some(e) = input.next_event() {
            self.pending.push_back(e);
        }
        let until = now - GRID;
        let mut last_g = None;
        while self.next_grid <= until {
            let g = self.next_grid;
            while self.pending.front().is_some_and(|e| e.time <= g) {
                if let Some(e) = self.pending.pop_front() {
                    self.event(e, place)?;
                }
            }
            self.sample(g, input, place)?;
            last_g = Some(g);
            self.next_grid = g + GRID;
        }
        self.end_gap()?;
        let dropped = input.dropped();
        if dropped > self.dropped_seen {
            let n = dropped - self.dropped_seen;
            self.dropped_seen = dropped;
            self.stats.gaps += n;
            let t = self.t(last_g.unwrap_or(until));
            self.write(&Line::Gap { t, n })?;
        }
        if let Some(g) = last_g {
            let t = self.t(g);
            self.look(now, t, look)?;
        }
        if now.saturating_since(self.last_flush) >= FLUSH_EVERY {
            self.last_flush = now;
            self.out.flush()?;
        }
        Ok(())
    }

    /// Writes the events still held back and flushes; the end of the recording.
    pub(crate) fn finish(mut self, place: &impl Place) -> io::Result<(W, TrackStats)> {
        while let Some(e) = self.pending.pop_front() {
            self.event(e, place)?;
        }
        self.end_gap()?;
        self.out.flush()?;
        let stats = self.stats;
        Ok((self.out.into_inner(), stats))
    }
}

fn button_of(button: rbs_input::Button) -> Option<rbs_cursor::Button> {
    use rbs_cursor::Button as B;
    use rbs_input::Button as I;
    Some(match button {
        I::Left => B::Left,
        I::Right => B::Right,
        I::Middle => B::Middle,
        I::Back => B::Back,
        I::Forward => B::Forward,
        _ => return None,
    })
}
