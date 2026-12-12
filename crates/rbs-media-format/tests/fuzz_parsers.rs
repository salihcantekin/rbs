//! Durability of the bitstream readers the FLV and fMP4 muxers (and the RTMP transport)
//! run on bytes they did not make: encoder extradata from vendor drivers, AMF0 command
//! bodies from a server. Damaged input must give a typed error, never a panic, an
//! endless loop or an allocation sized from the wire; valid input must survive a write
//! and read round trip.
//!
//! Seeded and deterministic: the fast tier runs a few thousand cases in milliseconds,
//! `slow_*` runs many more (ADR-0032 tiers; the cargo-fuzz targets in `fuzz/` cover the
//! same functions with coverage guidance).

#![allow(clippy::unwrap_used, clippy::expect_used)] // Tests fail by panicking.

use rbs_media_format::aac::AudioSpecificConfig;
use rbs_media_format::amf0::{self, Decoded, Value};
use rbs_media_format::av1::Av1Config;
use rbs_media_format::avc::AvcConfig;
use rbs_media_format::hvcc::Hvcc;
use rbs_media_format::nal;

/// SplitMix64: tiny, seeded, the same sequence on every platform.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
    fn byte(&mut self) -> u8 {
        self.next() as u8
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.byte()).collect()
    }
}

/// Random bytes, or a valid seed with damage: flipped bits, a cut, a spliced run of
/// start codes or length fields set to their maximum.
fn input(rng: &mut Rng, seeds: &[Vec<u8>]) -> Vec<u8> {
    if seeds.is_empty() || rng.below(4) == 0 {
        let n = rng.below(64);
        return rng.bytes(n);
    }
    let mut b = seeds[rng.below(seeds.len())].clone();
    for _ in 0..=rng.below(4) {
        match rng.below(5) {
            0 => {
                let at = rng.below(b.len());
                if let Some(x) = b.get_mut(at) {
                    *x ^= 1 << rng.below(8);
                }
            }
            1 => b.truncate(rng.below(b.len() + 1)),
            2 => {
                let at = rng.below(b.len() + 1);
                let run: &[u8] =
                    [&[0, 0, 1][..], &[0, 0, 0, 1], &[0xff, 0xff], &[0x80; 9]][rng.below(4)];
                b.splice(at..at, run.iter().copied());
            }
            3 => {
                let at = rng.below(b.len());
                if let Some(x) = b.get_mut(at) {
                    *x = [0, 0xff, 0x7f, 0x80][rng.below(4)];
                }
            }
            _ => {
                let extra = rng.below(8);
                b.extend(rng.bytes(extra));
            }
        }
    }
    b
}

/// A NAL unit body with no start code inside it (no `00 00 0x` run), at least four
/// bytes (an SPS carries its profile and level in bytes 1 to 3).
fn nal_unit(rng: &mut Rng) -> Vec<u8> {
    let n = 4 + rng.below(24);
    (0..n).map(|_| rng.byte() | 0x01).collect()
}

fn avc_seeds(rng: &mut Rng) -> Vec<Vec<u8>> {
    (0..4)
        .map(|_| {
            let sps = nal_unit(rng);
            let pps = nal_unit(rng);
            let mut out = Vec::new();
            AvcConfig::build(&[&sps], &[&pps], &mut out).unwrap();
            out
        })
        .collect()
}

fn hvcc_seed(rng: &mut Rng) -> Vec<u8> {
    let mut d = vec![1];
    d.extend(rng.bytes(20));
    d.push(0xfc | 3);
    d.push(3);
    for kind in [32_u8, 33, 34] {
        let unit = nal_unit(rng);
        d.push(0x80 | kind);
        d.extend_from_slice(&1u16.to_be_bytes());
        d.extend_from_slice(&(unit.len() as u16).to_be_bytes());
        d.extend(unit);
    }
    d
}

fn av1_config(rng: &mut Rng) -> Av1Config {
    let mut c = Av1Config::from_extradata(&av1c_minimal()).unwrap();
    c.profile = rng.below(3) as u8;
    c.level = rng.below(32) as u8;
    c.tier = rng.below(2) == 1;
    c.high_bitdepth = rng.below(2) == 1;
    c.twelve_bit = c.high_bitdepth && c.profile == 2 && rng.below(2) == 1;
    c.monochrome = rng.below(2) == 1;
    c.subsampling_x = rng.below(2) == 1;
    c.subsampling_y = c.subsampling_x && rng.below(2) == 1;
    c.chroma_sample_position = rng.below(4) as u8;
    c.config_obus = Vec::new();
    c
}

/// An av1C record with no config OBUs: marker and version, then three bytes of fields.
fn av1c_minimal() -> Vec<u8> {
    vec![0x81, 0x00, 0x0c, 0x00]
}

/// Every reader on one input. Errors are fine; panics fail the test.
fn read_everything(data: &[u8]) {
    let _ = AudioSpecificConfig::parse(data);
    let _ = AvcConfig::parse(data);
    let mut out = Vec::new();
    let _ = AvcConfig::from_annexb(data, &mut out);
    let _ = Hvcc::parse(data);
    let _ = Av1Config::parse(data);
    let _ = Av1Config::from_extradata(data);
    let _ = Av1Config::from_obus(data);
    let _ = amf0::decode(data);
    let _ = amf0::decode_all(data);
    for unit in nal::annexb_units(data) {
        assert!(unit.len() <= data.len());
    }
    let _ = nal::annexb_first_header(data);
    let _ = nal::annexb_unit_headers(data).count();
    for size in [1, 2, 3, 4, 0, 5, 8] {
        // Each step consumes at least the prefix, so the walk ends.
        let mut steps = 0;
        for unit in nal::length_prefixed_units(data, size) {
            steps += 1;
            assert!(steps <= data.len() + 1, "length walk does not advance");
            if unit.is_err() {
                break;
            }
        }
    }
    let mut out = Vec::new();
    let _ = nal::annexb_to_length_prefixed(data, &mut out);
}

fn run_damaged(seeds_from: u64, cases: u64) {
    for seed in seeds_from..seeds_from + cases {
        let mut rng = Rng(seed);
        let mut seeds = avc_seeds(&mut rng);
        seeds.push(hvcc_seed(&mut rng));
        let mut av1c = Vec::new();
        av1_config(&mut rng).build(&mut av1c);
        seeds.push(av1c);
        seeds.push(AudioSpecificConfig::lc(48_000, 2).map(asc_bytes).unwrap());
        let mut amf = Vec::new();
        amf0::object(
            &mut amf,
            &[
                ("width", Value::Number(1920.0)),
                ("codec", Value::String("avc1")),
            ],
        );
        seeds.push(amf);
        read_everything(&input(&mut rng, &seeds));
    }
}

fn asc_bytes(c: AudioSpecificConfig) -> Vec<u8> {
    let v = (u16::from(c.object_type) << 11)
        | (u16::from(c.sample_rate_index) << 7)
        | (u16::from(c.channels) << 3);
    v.to_be_bytes().to_vec()
}

#[test]
fn damaged_extradata_and_command_bodies_give_errors_not_panics() {
    run_damaged(0, 4_000);
}

#[test]
fn deeply_nested_amf0_is_refused_without_recursing_deeper() {
    // Objects nested 10 000 deep: a reader without a depth limit overflows its stack.
    let mut deep = Vec::new();
    for _ in 0..10_000 {
        deep.push(0x03); // object
        deep.extend_from_slice(&1u16.to_be_bytes());
        deep.push(b'a');
    }
    assert!(amf0::decode(&deep).is_err());
    // A strict array whose count claims four billion elements, with none there.
    let huge = [0x0a, 0xff, 0xff, 0xff, 0xff];
    assert!(amf0::decode(&huge).is_err());
}

#[test]
fn parameter_sets_round_trip_through_avcc() {
    for seed in 0..500 {
        let mut rng = Rng(seed);
        let sps: Vec<Vec<u8>> = (0..1 + rng.below(3)).map(|_| nal_unit(&mut rng)).collect();
        let pps: Vec<Vec<u8>> = (0..1 + rng.below(3)).map(|_| nal_unit(&mut rng)).collect();
        let s: Vec<&[u8]> = sps.iter().map(Vec::as_slice).collect();
        let p: Vec<&[u8]> = pps.iter().map(Vec::as_slice).collect();
        let mut record = Vec::new();
        AvcConfig::build(&s, &p, &mut record).unwrap();
        let parsed = AvcConfig::parse(&record).unwrap();
        assert_eq!(parsed.sps, s, "seed {seed}");
        assert_eq!(parsed.pps, p, "seed {seed}");
        assert_eq!(parsed.length_size, 4);
    }
}

#[test]
fn annexb_and_length_prefixed_carry_the_same_units() {
    for seed in 0..500 {
        let mut rng = Rng(seed);
        let units: Vec<Vec<u8>> = (0..1 + rng.below(6)).map(|_| nal_unit(&mut rng)).collect();
        let mut annexb = Vec::new();
        for u in &units {
            let code: &[u8] = if rng.below(2) == 0 {
                &[0, 0, 1]
            } else {
                &[0, 0, 0, 1]
            };
            annexb.extend_from_slice(code);
            annexb.extend_from_slice(u);
        }
        let found: Vec<&[u8]> = nal::annexb_units(&annexb).collect();
        assert_eq!(found, units, "seed {seed}");
        let mut prefixed = Vec::new();
        nal::annexb_to_length_prefixed(&annexb, &mut prefixed).unwrap();
        let back: Vec<&[u8]> = nal::length_prefixed_units(&prefixed, 4)
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(back, units, "seed {seed}");
    }
}

#[test]
fn av1c_round_trips_every_field() {
    for seed in 0..500 {
        let mut rng = Rng(seed);
        let c = av1_config(&mut rng);
        let mut out = Vec::new();
        c.build(&mut out);
        assert_eq!(Av1Config::parse(&out).unwrap(), c, "seed {seed}");
    }
}

#[test]
fn amf0_values_round_trip() {
    for seed in 0..500 {
        let mut rng = Rng(seed);
        let texts: Vec<String> = (0..4)
            .map(|_| {
                let n = [0, 3, 70_000][rng.below(3)];
                (0..n).map(|i| char::from(b'a' + (i % 26) as u8)).collect()
            })
            .collect();
        let values: Vec<Value<'_>> = (0..1 + rng.below(6))
            .map(|i| match rng.below(4) {
                0 => Value::Number(f64::from_bits(rng.next()).clamp(-1e300, 1e300)),
                1 => Value::Bool(rng.below(2) == 1),
                2 => Value::String(&texts[i % texts.len()]),
                _ => Value::Null,
            })
            .collect();
        let mut wire = Vec::new();
        for v in &values {
            amf0::value(&mut wire, v);
        }
        let back = amf0::decode_all(&wire).unwrap();
        assert_eq!(back.len(), values.len(), "seed {seed}");
        for (v, d) in values.iter().zip(&back) {
            match (v, d) {
                (Value::Number(a), Decoded::Number(b)) => {
                    assert!(a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()))
                }
                (Value::Bool(a), Decoded::Bool(b)) => assert_eq!(a, b),
                (Value::String(a), Decoded::String(b)) => assert_eq!(a, b),
                (Value::Null, Decoded::Null) => {}
                other => panic!("seed {seed}: {other:?}"),
            }
        }
    }
}

#[test]
fn every_aac_rate_and_layout_round_trips() {
    for rate in rbs_media_format::aac::SAMPLE_RATES {
        for channels in 1..=7 {
            let c = AudioSpecificConfig::lc(rate, channels).unwrap();
            assert_eq!(AudioSpecificConfig::parse(&asc_bytes(c)).unwrap(), c);
        }
    }
}

#[test]
#[ignore = "slow: 400 000 damaged inputs, about a minute"]
fn slow_damaged_extradata_and_command_bodies_give_errors_not_panics() {
    run_damaged(1_000_000, 400_000);
}
