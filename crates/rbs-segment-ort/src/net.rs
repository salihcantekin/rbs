//! The three networks: their model names, input shapes, normalisation and the pure
//! preprocessing, all testable without ONNX Runtime.

use rbs_segment::LevelId;

/// Which network a level runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Net {
    /// MediaPipe selfie segmentation: fixed 256x256, values 0..1, output `alphas`.
    MediaPipe,
    /// MODNet webcam: sides multiples of 32, values -1..1, output `output`.
    Modnet,
    /// Robust Video Matting: any size, values 0..1, four recurrent states, output `pha`.
    Rvm,
}

/// What the backend needs to know about a level.
#[derive(Debug, Clone, Copy)]
pub struct Spec {
    /// The level.
    pub level: LevelId,
    /// The network.
    pub net: Net,
    /// The model's name for the [`crate::ModelSource`]: full precision (32-bit floats),
    /// the model every machine can run.
    pub model: &'static str,
    /// A half-precision (16-bit floats in and out) copy of the same network, preferred
    /// on the GPU when present: about half the memory traffic. `model` is the fallback
    /// when it is missing, fails its check, or its session cannot start.
    pub half_model: Option<&'static str>,
    /// Milliseconds per frame (picture in to matte out, 512x288) on an RTX 4090 through DirectML (measured 2026-11-24).
    pub gpu_ms: f32,
    /// The cost text's note.
    pub note: &'static str,
}

/// The level's network.
pub fn spec_of(level: LevelId) -> Option<Spec> {
    Some(match level {
        LevelId::Low => Spec {
            level,
            net: Net::MediaPipe,
            model: "mediapipe-selfie-256",
            half_model: None,
            gpu_ms: 1.8,
            note: "fast, coarse edges",
        },
        LevelId::Medium => Spec {
            level,
            net: Net::Modnet,
            model: "modnet-webcam",
            half_model: None,
            gpu_ms: 6.3,
            note: "balanced",
        },
        LevelId::High => Spec {
            level,
            net: Net::Rvm,
            model: "rvm-mobilenetv3-fp32",
            half_model: Some("rvm-mobilenetv3-fp16"),
            gpu_ms: 11.0,
            note: "best edges and hair, remembers earlier pictures",
        },
        _ => return None,
    })
}

/// One model a session may run: its name and whether its tensors are half precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    /// The model's name for the [`crate::ModelSource`].
    pub name: &'static str,
    /// Input, recurrent states and output are 16-bit floats (`downsample_ratio` stays
    /// 32-bit, as in the official RVM export).
    pub half: bool,
}

/// The models a session of `spec` tries, best first, of those `exists` says are there:
/// the half-precision copy first when `prefer_half` (the GPU), then the full one. The
/// processor runs half precision slower, so it never prefers it.
pub fn choices(spec: &Spec, prefer_half: bool, exists: impl Fn(&str) -> bool) -> Vec<Choice> {
    let half = spec
        .half_model
        .filter(|_| prefer_half)
        .map(|name| Choice { name, half: true });
    let full = Some(Choice {
        name: spec.model,
        half: false,
    });
    [half, full]
        .into_iter()
        .flatten()
        .filter(|c| exists(c.name))
        .collect()
}

/// The picture size the network runs at for a small picture of `width` x `height`.
pub fn input_dims(net: Net, width: u32, height: u32) -> (u32, u32) {
    match net {
        Net::MediaPipe => (256, 256),
        Net::Modnet => (round32(width), round32(height)),
        Net::Rvm => (width.max(1), height.max(1)),
    }
}

fn round32(v: u32) -> u32 {
    (((v + 16) / 32) * 32).max(32)
}

/// The downsample ratio RVM runs its backbone at: the long side about 512 pixels (a smaller backbone
/// loses a fast-moving hand: measured 2026-11-24).
pub fn rvm_ratio(width: u32, height: u32) -> f32 {
    (512.0 / width.max(height).max(1) as f32).min(1.0)
}

/// Fills `out` (NCHW, RGB) with `bgra` of `sw` x `sh` resized bilinearly to `dw` x `dh`
/// and normalised for `net`. Reuses `out`'s capacity.
pub fn fill_input(net: Net, bgra: &[u8], sw: u32, sh: u32, dw: u32, dh: u32, out: &mut Vec<f32>) {
    let (sw, sh, dw, dh) = (sw as usize, sh as usize, dw as usize, dh as usize);
    let plane = dw * dh;
    out.clear();
    out.resize(plane * 3, 0.0);
    if sw == 0 || sh == 0 || bgra.len() < sw * sh * 4 {
        return;
    }
    let (scale, bias) = match net {
        Net::Modnet => (1.0 / 127.5, -1.0),
        _ => (1.0 / 255.0, 0.0),
    };
    let fx = sw as f32 / dw as f32;
    let fy = sh as f32 / dh as f32;
    for y in 0..dh {
        let sy = ((y as f32 + 0.5) * fy - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = sy as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let wy = sy - y0 as f32;
        for x in 0..dw {
            let sx = ((x as f32 + 0.5) * fx - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = sx as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let wx = sx - x0 as f32;
            let at = |px: usize, py: usize, c: usize| f32::from(bgra[(py * sw + px) * 4 + c]);
            // BGRA in memory: channel 2 is red, 1 green, 0 blue.
            for (plane_index, c) in [2usize, 1, 0].into_iter().enumerate() {
                let top = at(x0, y0, c) * (1.0 - wx) + at(x1, y0, c) * wx;
                let bottom = at(x0, y1, c) * (1.0 - wx) + at(x1, y1, c) * wx;
                let v = top * (1.0 - wy) + bottom * wy;
                out[plane_index * plane + y * dw + x] = v * scale + bias;
            }
        }
    }
}

/// Fills `out` with `input` as half-precision floats, reusing its capacity.
pub fn to_half(input: &[f32], out: &mut Vec<half::f16>) {
    out.clear();
    out.extend(input.iter().map(|v| half::f16::from_f32(*v)));
}

/// Fills `out` with a half-precision plane as 32-bit floats, reusing its capacity.
pub fn from_half(input: &[half::f16], out: &mut Vec<f32>) {
    out.clear();
    out.extend(input.iter().map(|v| v.to_f32()));
}

/// Converts a network's alpha plane (0..1) to one byte per pixel.
pub fn alpha_to_bytes(alpha: &[f32], out: &mut Vec<u8>) {
    out.clear();
    out.extend(
        alpha
            .iter()
            .map(|a| (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_sizes_follow_the_network() {
        assert_eq!(input_dims(Net::MediaPipe, 512, 288), (256, 256));
        assert_eq!(input_dims(Net::Modnet, 384, 216), (384, 224));
        assert_eq!(input_dims(Net::Modnet, 5, 5), (32, 32));
        assert_eq!(input_dims(Net::Rvm, 512, 288), (512, 288));
        assert!((rvm_ratio(512, 288) - 1.0).abs() < 1e-6);
        assert!((rvm_ratio(1024, 576) - 0.5).abs() < 1e-6);
        assert!((rvm_ratio(200, 100) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_blue_green_red_picture_fills_the_planes_in_rgb_order() {
        // One pixel, BGRA (10, 20, 30, 255): red 30, green 20, blue 10.
        let mut out = Vec::new();
        fill_input(Net::Rvm, &[10, 20, 30, 255], 1, 1, 2, 2, &mut out);
        assert_eq!(out.len(), 12);
        assert!((out[0] - 30.0 / 255.0).abs() < 1e-6, "red plane");
        assert!((out[4] - 20.0 / 255.0).abs() < 1e-6, "green plane");
        assert!((out[8] - 10.0 / 255.0).abs() < 1e-6, "blue plane");
    }

    #[test]
    fn modnet_values_run_from_minus_one_to_one() {
        let mut out = Vec::new();
        fill_input(Net::Modnet, &[0, 255, 0, 255], 1, 1, 1, 1, &mut out);
        assert!((out[0] + 1.0).abs() < 1e-6 && (out[1] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_gpu_tries_the_half_precision_rvm_first_and_falls_back_to_full() {
        let spec = spec_of(LevelId::High).unwrap();
        let all = |_: &str| true;
        let names = |c: Vec<Choice>| c.iter().map(|c| (c.name, c.half)).collect::<Vec<_>>();
        assert_eq!(
            names(choices(&spec, true, all)),
            vec![
                ("rvm-mobilenetv3-fp16", true),
                ("rvm-mobilenetv3-fp32", false)
            ]
        );
        // The processor runs half precision slower: only the full model.
        assert_eq!(
            names(choices(&spec, false, all)),
            vec![("rvm-mobilenetv3-fp32", false)]
        );
        // Only the half copy there: it alone; neither: nothing to open.
        let only_half = |n: &str| n.ends_with("fp16");
        assert_eq!(
            names(choices(&spec, true, only_half)),
            vec![("rvm-mobilenetv3-fp16", true)]
        );
        assert!(choices(&spec, true, |_| false).is_empty());
        // The other networks have no half copy.
        let low = spec_of(LevelId::Low).unwrap();
        assert_eq!(
            names(choices(&low, true, all)),
            vec![("mediapipe-selfie-256", false)]
        );
    }

    #[test]
    fn half_precision_round_trips_matte_values_closely() {
        let values = [0.0_f32, 0.25, 0.5, 0.731, 1.0];
        let mut half = Vec::new();
        to_half(&values, &mut half);
        let mut back = Vec::new();
        from_half(&half, &mut back);
        for (a, b) in values.iter().zip(&back) {
            // An 8-bit matte step is 1/255; half precision is far finer on 0..1.
            assert!((a - b).abs() < 1.0 / 1024.0, "{a} came back as {b}");
        }
    }

    #[test]
    fn alpha_becomes_bytes() {
        let mut out = Vec::new();
        alpha_to_bytes(&[0.0, 0.5, 1.0, 2.0, -1.0], &mut out);
        assert_eq!(out, vec![0, 128, 255, 255, 0]);
    }
}
