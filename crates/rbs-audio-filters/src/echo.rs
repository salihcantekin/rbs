//! Echo cancellation for a microphone (ADR-0207, spec `echo-canceller-port.md`).
//!
//! The filter removes what the guest's speakers played from the guest's microphone. The
//! played sound, the *reference*, is not a graph input (the return playback bypasses
//! the mixer, ADR-0206 decision 9): its player pushes it into a [`ReferenceProducer`]
//! registered under a number, and the filter's `reference` setting names that number.
//!
//! The echo canceller itself is an [`EchoCanceller`](rbs_aec::EchoCanceller) made by a
//! factory the composition root installs with [`install_canceller_factory`] (this crate
//! knows no library, principle P1). A filter made while no factory is installed is
//! refused.
//!
//! The filter treats its channels as one microphone: it mixes them to mono, cancels, and
//! writes the result to every channel. It handles graphs at 48 kHz whose block is a
//! multiple of 480 frames (10 ms); anything else is refused by `make`. Its latency is
//! the canceller's. `process` allocates nothing and takes no lock: the reference is read
//! from a lock-free ring, and the registry is only touched in `make`.
//!
//! This filter is registered hidden ([`crate::Listing::Hidden`]): the UI lists
//! it when the return feed's playback exists (ADR-0206 stage 3).

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use rbs_aec::{AecSettings, EchoCanceller, EchoCancellerFactory, block_len};
use rbs_core::media::MAX_CHANNELS;
use rbs_graph::node::NodeTypeId;
use rbs_params::{Field, ParamError, Values};

use crate::{AudioDsp, AudioFilterType, DspSetup, FilterMeter, amp_to_db, clean};

/// Type id of [`EchoCancel`].
pub const ECHO_CANCEL: &str = "org.rbs.audio-filter.echo-cancel";

const RATE: u32 = 48_000;
/// Samples in one 10 ms block.
const BLOCK: usize = 480;
/// Capacity of a reference ring in samples (about 170 ms).
const RING: usize = 8192;
/// Blocks of reference kept; more than this are dropped from the oldest end.
const KEEP_BLOCKS: usize = 8;

static FIELDS: [Field; 1] = [
    Field::number("reference", "Reference", 0.0, 65535.0, 0.0, 1.0, "")
        .with_help("The number of the playback whose sound is removed from this microphone."),
];

/// One reference ring: a single producer (the playback) and a single consumer (the
/// filter), by atomics only.
struct Ring {
    samples: Box<[AtomicU32]>,
    /// Samples ever pushed.
    head: AtomicU64,
    /// Samples ever read or skipped.
    tail: AtomicU64,
    /// Samples the producer could not queue.
    dropped: AtomicU64,
}

impl Ring {
    fn new() -> Self {
        Self {
            samples: (0..RING).map(|_| AtomicU32::new(0)).collect(),
            head: AtomicU64::new(0),
            tail: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
        }
    }
}

/// The playback's end of a reference ring. Push what the output device was given.
pub struct ReferenceProducer {
    ring: Arc<Ring>,
}

impl ReferenceProducer {
    /// Queues mono samples (the played mix mixed to mono). Real time: no allocation,
    /// lock or blocking. What does not fit is dropped and counted.
    pub fn push(&self, mono: &[f32]) {
        let head = self.ring.head.load(Ordering::Relaxed);
        let tail = self.ring.tail.load(Ordering::Acquire);
        let free = RING - (head - tail) as usize;
        let take = mono.len().min(free);
        for (i, x) in mono.iter().take(take).enumerate() {
            let at = ((head + i as u64) % RING as u64) as usize;
            self.ring.samples[at].store(x.to_bits(), Ordering::Relaxed);
        }
        self.ring.head.store(head + take as u64, Ordering::Release);
        if take < mono.len() {
            self.ring
                .dropped
                .fetch_add((mono.len() - take) as u64, Ordering::Relaxed);
        }
    }

    /// Samples dropped because the filter did not keep up.
    pub fn dropped(&self) -> u64 {
        self.ring.dropped.load(Ordering::Relaxed)
    }
}

type Registry = Mutex<Vec<(u32, Arc<Ring>)>>;
type FactorySlot = Mutex<Option<Arc<dyn EchoCancellerFactory>>>;

fn registry() -> &'static Registry {
    static R: OnceLock<Registry> = OnceLock::new();
    R.get_or_init(|| Mutex::new(Vec::new()))
}

fn factory_slot() -> &'static FactorySlot {
    static F: OnceLock<FactorySlot> = OnceLock::new();
    F.get_or_init(|| Mutex::new(None))
}

/// The ring of reference `id`, made on first use: a filter and its playback find the
/// same ring whichever starts first. Cold path.
fn ring_of(id: u32) -> Arc<Ring> {
    let Ok(mut r) = registry().lock() else {
        return Arc::new(Ring::new());
    };
    if let Some((_, ring)) = r.iter().find(|(i, _)| *i == id) {
        return Arc::clone(ring);
    }
    let ring = Arc::new(Ring::new());
    r.push((id, Arc::clone(&ring)));
    ring
}

/// The producer of reference `id`. The same ring as a filter that names `id` reads,
/// whichever of the two is made first. Cold path.
pub fn register_reference(id: u32) -> ReferenceProducer {
    ReferenceProducer { ring: ring_of(id) }
}

/// Removes the reference `id`. Filters already made keep their ring and see silence.
pub fn unregister_reference(id: u32) {
    if let Ok(mut r) = registry().lock() {
        r.retain(|(i, _)| *i != id);
    }
}

/// Lock-free cache of `(sample_rate_hz, block_frames) -> latency_frames + 1` (0 = empty),
/// cleared when [`install_canceller_factory`] installs a new factory.
static LATENCY_CACHE: [AtomicU64; 8] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];

fn pack_latency_key(setup: DspSetup) -> Option<u64> {
    let rate = u64::from(setup.format.sample_rate.hz());
    let block = u64::from(u16::try_from(setup.block_frames).ok()?);
    Some((rate << 32) | (block << 16))
}

/// Installs the factory that makes the cancellers (composition root, once).
pub fn install_canceller_factory(factory: Arc<dyn EchoCancellerFactory>) {
    if let Ok(mut f) = factory_slot().lock() {
        *f = Some(factory);
    }
    for slot in &LATENCY_CACHE {
        slot.store(0, Ordering::Release);
    }
}

/// The echo cancellation filter type.
#[derive(Debug, Clone, Copy, Default)]
pub struct EchoCancel;

impl AudioFilterType for EchoCancel {
    fn type_id(&self) -> NodeTypeId {
        NodeTypeId::new(ECHO_CANCEL)
    }
    fn name(&self) -> &str {
        "Echo cancellation"
    }
    fn fields(&self) -> &[Field] {
        &FIELDS
    }
    fn make(&self, setup: DspSetup, values: &Values) -> Result<Box<dyn AudioDsp>, ParamError> {
        Ok(Box::new(EchoDsp::new(setup, values)?))
    }
    fn latency_frames(&self, setup: DspSetup) -> u32 {
        if let Some(key) = pack_latency_key(setup) {
            for slot in &LATENCY_CACHE {
                let v = slot.load(Ordering::Acquire);
                if v != 0 && (v & !0xffff) == key {
                    return ((v & 0xffff) - 1) as u32;
                }
            }
            let lat = EchoDsp::new(setup, &Values::defaults(self as &dyn AudioFilterType))
                .map_or(0, |d| d.latency);
            if let Ok(packed_lat) = u16::try_from(lat.saturating_add(1)) {
                let entry = key | u64::from(packed_lat);
                for slot in &LATENCY_CACHE {
                    let v = slot.load(Ordering::Acquire);
                    if v == 0
                        && slot
                            .compare_exchange(0, entry, Ordering::AcqRel, Ordering::Acquire)
                            .is_ok()
                    {
                        break;
                    }
                    if (v & !0xffff) == key {
                        break;
                    }
                }
            }
            return lat;
        }
        EchoDsp::new(setup, &Values::defaults(self as &dyn AudioFilterType))
            .map_or(0, |d| d.latency)
    }
}

/// The echo cancellation DSP.
pub struct EchoDsp {
    aec: Box<dyn EchoCanceller>,
    reference: Option<Arc<Ring>>,
    latency: u32,
    channels: usize,
    mono: [f32; BLOCK],
    far: [f32; BLOCK],
    clean: [f32; BLOCK],
    /// Blocks processed without a full reference block queued.
    starved: u64,
    meter: Arc<FilterMeter>,
}

impl EchoDsp {
    /// A filter for `setup` with `values`. Refused unless the graph is 48 kHz with a
    /// block that is a multiple of 480 frames and a canceller factory is installed.
    pub fn new(setup: DspSetup, values: &Values) -> Result<Self, ParamError> {
        if setup.format.sample_rate.hz() != RATE
            || setup.block_frames == 0
            || !(setup.block_frames as usize).is_multiple_of(BLOCK)
        {
            return Err(ParamError::Unsupported(
                "echo cancellation needs 48 kHz audio in blocks of 480 frames",
            ));
        }
        let factory = factory_slot()
            .lock()
            .ok()
            .and_then(|f| f.clone())
            .ok_or(ParamError::Unsupported("no echo canceller is installed"))?;
        let aec = factory
            .create(&AecSettings::new(RATE))
            .map_err(|_| ParamError::Unsupported("the echo canceller could not be made"))?;
        debug_assert_eq!(block_len(RATE), BLOCK);
        let latency = aec.latency_samples();
        let channels = setup.format.channels.channels().clamp(1, MAX_CHANNELS);
        let id = values.number(0).clamp(0.0, 65535.0) as u32;
        Ok(Self {
            aec,
            reference: Some(ring_of(id)),
            latency,
            channels,
            mono: [0.0; BLOCK],
            far: [0.0; BLOCK],
            clean: [0.0; BLOCK],
            starved: 0,
            meter: Arc::new(FilterMeter::default()),
        })
    }

    /// Blocks that found no reference queued (read on a cold thread).
    pub fn starved_blocks(&self) -> u64 {
        self.starved
    }

    /// Takes one block of reference into `far`, or silence when none is queued. Old
    /// reference beyond [`KEEP_BLOCKS`] is skipped so a stalled filter catches up.
    fn take_reference(&mut self) {
        let Some(ring) = &self.reference else {
            self.far.fill(0.0);
            return;
        };
        let head = ring.head.load(Ordering::Acquire);
        let mut tail = ring.tail.load(Ordering::Relaxed);
        let keep = (KEEP_BLOCKS * BLOCK) as u64;
        if head - tail > keep {
            tail = head - keep;
        }
        if head - tail >= BLOCK as u64 {
            for (i, slot) in self.far.iter_mut().enumerate() {
                let at = ((tail + i as u64) % RING as u64) as usize;
                *slot = f32::from_bits(ring.samples[at].load(Ordering::Relaxed));
            }
            ring.tail.store(tail + BLOCK as u64, Ordering::Release);
        } else {
            self.far.fill(0.0);
            self.starved += 1;
            ring.tail.store(tail, Ordering::Release);
        }
    }
}

impl AudioDsp for EchoDsp {
    fn set(&mut self, _values: &Values) {
        // The reference is chosen when the filter is made; a new one makes a new filter.
    }

    fn reset(&mut self) {
        self.starved = 0;
    }

    fn process(&mut self, channels: &mut [&mut [f32]], frames: usize) {
        let n = channels.len().min(self.channels);
        if n == 0 {
            return;
        }
        let mut peak = 0.0f32;
        let mut start = 0;
        while start + BLOCK <= frames {
            for (i, slot) in self.mono.iter_mut().enumerate() {
                let mut sum = 0.0f32;
                for ch in channels.iter().take(n) {
                    let x = ch.get(start + i).copied().unwrap_or(0.0);
                    sum += if x.is_finite() { x } else { 0.0 };
                }
                *slot = sum / n as f32;
                peak = peak.max(slot.abs());
            }
            self.take_reference();
            let ok = self.aec.analyze_reference(&self.far).is_ok()
                && self.aec.cancel(&self.mono, &mut self.clean).is_ok();
            if !ok {
                // The canceller failed (the adapter passes audio through itself when
                // it is poisoned); keep the microphone as it is.
                self.clean.copy_from_slice(&self.mono);
            }
            for ch in channels.iter_mut().take(n) {
                for (i, slot) in ch.iter_mut().skip(start).take(BLOCK).enumerate() {
                    *slot = clean(self.clean[i]);
                }
            }
            start += BLOCK;
        }
        self.meter
            .store(amp_to_db(peak), self.meter.gain_reduction_db());
    }

    fn meter(&self) -> Option<Arc<FilterMeter>> {
        Some(Arc::clone(&self.meter))
    }

    fn latency_frames(&self) -> u32 {
        self.latency
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use rbs_aec_sonora::SonoraAecFactory;
    use rbs_core::media::AudioFormat;
    use rbs_params::Value;

    fn setup() -> DspSetup {
        DspSetup::new(AudioFormat::STEREO_48K, BLOCK as u32)
    }

    fn install() {
        install_canceller_factory(Arc::new(SonoraAecFactory));
    }

    fn values(reference: u32) -> Values {
        Values::defaults(&EchoCancel as &dyn AudioFilterType)
            .with(
                &EchoCancel as &dyn AudioFilterType,
                [("reference", Value::Number(reference as f32))],
            )
            .expect("valid")
    }

    /// Deterministic speech-like noise (xorshift through a one-pole low-pass).
    fn noise(len: usize, seed: u32) -> Vec<f32> {
        let (mut s, mut lp) = (seed, 0.0f32);
        (0..len)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                lp = 0.9 * lp + 0.1 * ((s as f32 / u32::MAX as f32) - 0.5);
                lp * 3.0
            })
            .collect()
    }

    /// The reference through a 50 ms delay and a decaying room response.
    fn room(reference: &[f32]) -> Vec<f32> {
        let ir: Vec<f32> = (0..400)
            .map(|k| (k as f32 * -0.015).exp() * if k % 7 == 0 { 0.3 } else { 0.05 })
            .collect();
        (0..reference.len())
            .map(|i| {
                ir.iter()
                    .enumerate()
                    .filter(|(k, _)| i >= 2400 + k)
                    .map(|(k, h)| h * reference[i - 2400 - k])
                    .sum()
            })
            .collect()
    }

    #[test]
    fn it_passes_the_filter_conformance_checks() {
        install();
        let problems = crate::conformance::check_type(&EchoCancel);
        assert!(problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn it_reports_the_latency_of_the_canceller() {
        install();
        assert_eq!(EchoCancel.latency_frames(setup()), 436);
    }

    #[test]
    fn it_refuses_other_rates_and_odd_blocks() {
        install();
        let odd = DspSetup::new(AudioFormat::STEREO_48K, 500);
        assert!(EchoCancel.make(odd, &values(0)).is_err());
        let format = AudioFormat::new(
            rbs_core::timing::SampleRate::HZ_44100,
            rbs_core::media::ChannelLayout::Stereo,
        )
        .expect("format");
        let rate = DspSetup::new(format, BLOCK as u32);
        assert!(EchoCancel.make(rate, &values(0)).is_err());
    }

    #[test]
    fn the_block_path_does_not_allocate() {
        install();
        let producer = register_reference(9001);
        let mut dsp = EchoCancel.make(setup(), &values(9001)).expect("make");
        let reference = noise(300 * BLOCK, 3);
        let echo = room(&reference);
        let run = |b: usize| {
            producer.push(&reference[b * BLOCK..(b + 1) * BLOCK]);
            let mut l = echo[b * BLOCK..(b + 1) * BLOCK].to_vec();
            let mut r = l.clone();
            let _ = (&mut l, &mut r);
            (l, r)
        };
        for b in 0..100 {
            let (mut l, mut r) = run(b);
            dsp.process(&mut [&mut l[..], &mut r[..]], BLOCK);
        }
        let mut blocks: Vec<(Vec<f32>, Vec<f32>)> = (100..300).map(run).collect();
        // `run` pushed all the reference at once; the ring keeps the newest blocks.
        let info = allocation_counter::measure(|| {
            for (l, r) in &mut blocks {
                dsp.process(&mut [&mut l[..], &mut r[..]], BLOCK);
            }
        });
        assert_eq!(info.count_total, 0, "{info:?}");
        unregister_reference(9001);
    }

    #[test]
    #[ignore = "slow: 15 s of audio through the AEC in a debug build"]
    fn slow_it_removes_the_echo_of_the_registered_reference() {
        install();
        let producer = register_reference(9002);
        let mut dsp = EchoCancel.make(setup(), &values(9002)).expect("make");
        let blocks = 1500;
        let reference = noise(blocks * BLOCK, 12345);
        let echo = room(&reference);
        let (mut e_in, mut e_out) = (0.0f64, 0.0f64);
        for b in 0..blocks {
            producer.push(&reference[b * BLOCK..(b + 1) * BLOCK]);
            let mic = &echo[b * BLOCK..(b + 1) * BLOCK];
            let (mut l, mut r) = (mic.to_vec(), mic.to_vec());
            dsp.process(&mut [&mut l[..], &mut r[..]], BLOCK);
            if b >= blocks - 500 {
                e_in += mic.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>();
                e_out += l.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>();
                assert_eq!(l, r, "every channel gets the same cleaned microphone");
            }
        }
        let erle = 10.0 * (e_in / e_out.max(1e-30)).log10();
        assert!(erle >= 25.0, "echo only {erle:.1} dB down");
        unregister_reference(9002);
    }
}
