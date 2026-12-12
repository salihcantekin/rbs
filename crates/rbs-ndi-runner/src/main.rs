//! `rbs-ndi-runner`: the helper executable that dynamically loads the user's NDI
//! runtime and streams picture and sound rings into studio-allocated shared memory
//! (ADR-0229 decisions 1, 2, 3, 5, 6).

use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::io::{self, BufReader, BufWriter, Write};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use rbs_ndi_ipc::{
    FoundSource, HEARTBEAT_PERIOD, HelperToStudio, IDLE_EXIT_AFTER, NdiQuality, PROTOCOL_VERSION,
    StudioToHelper, decode_studio, encode_helper, read_frame, write_frame,
};
use rbs_ndi_runner::convert::{
    NDI_YUV_RANGE, color_matrix_for_height, planar_f32_to_interleaved, uyva_to_rgba8, uyvy_to_nv12,
};
use rbs_ndi_runner::fake::{FakeOptions, run_fake};
use rbs_ndi_runner::ffi::{
    BANDWIDTH_AUDIO_ONLY, BANDWIDTH_HIGHEST, BANDWIDTH_LOWEST, COLOR_FORMAT_FASTEST,
    COLOR_FORMAT_RGBX_RGBA, FOURCC_NV12, FOURCC_RGBA, FOURCC_RGBX, FOURCC_UYVA, FOURCC_UYVY,
    FRAME_TYPE_AUDIO, FRAME_TYPE_METADATA, FRAME_TYPE_VIDEO, NDI_RECV_TIMESTAMP_UNDEFINED,
    NdiAudioFrameV3, NdiFindCreate, NdiMetadataFrame, NdiRecvCreateV3, NdiSource, NdiVideoFrameV2,
};
use rbs_ndi_runner::loader::LoadedNdi;
use rbs_ndi_shm::{NdiSection, PixelLayout, RawPictureMeta, RawSoundMeta};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut stdin = BufReader::new(io::stdin());
    let mut stdout = BufWriter::new(io::stdout());

    if args.iter().any(|a| a == "--fake") {
        let crash_after = args
            .iter()
            .find_map(|a| a.strip_prefix("--crash-after=")?.parse::<u32>().ok());
        let hang = args.iter().any(|a| a == "--hang");
        let _ = run_fake(&mut stdin, &mut stdout, FakeOptions { crash_after, hang });
        return;
    }

    let ndi = match LoadedNdi::load() {
        Ok(ndi) => Arc::new(ndi),
        Err(e) => {
            let _ = send_msg(
                &mut stdout,
                &HelperToStudio::Failed {
                    receiver: 0,
                    reason: e.reason().into(),
                },
            );
            std::process::exit(7);
        }
    };

    if let Some(init) = ndi.table().initialize {
        // SAFETY: called once at helper startup before any NDI API use.
        let ok = unsafe { init() };
        if !ok {
            let _ = send_msg(
                &mut stdout,
                &HelperToStudio::Failed {
                    receiver: 0,
                    reason: rbs_ndi_ipc::REASON_RUNTIME_MISSING.into(),
                },
            );
            std::process::exit(4);
        }
    }

    let out = Arc::new(Mutex::new(stdout));
    {
        if let Ok(mut w) = out.lock() {
            let _ = send_msg(
                &mut *w,
                &HelperToStudio::Hello {
                    version: PROTOCOL_VERSION,
                    runtime_version: ndi.runtime_version(),
                },
            );
        }
    }

    run_live(&ndi, &mut stdin, out);
}

struct LiveReceiver {
    stop: Arc<AtomicBool>,
    bandwidth: Arc<AtomicI32>,
    normal_bandwidth: i32,
    join: Option<JoinHandle<()>>,
}

struct LiveFinder {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

fn run_live(
    ndi: &Arc<LoadedNdi>,
    input: &mut impl io::Read,
    out: Arc<Mutex<BufWriter<io::Stdout>>>,
) {
    let mut receivers: HashMap<u64, LiveReceiver> = HashMap::new();
    let mut finder: Option<LiveFinder> = None;
    let mut idle_since: Option<Instant> = Some(Instant::now());

    while let Ok(Some(raw)) = read_frame(input) {
        let Ok(msg) = decode_studio(&raw) else {
            continue;
        };
        match msg {
            StudioToHelper::Find { active } => {
                if active && finder.is_none() {
                    let stop = Arc::new(AtomicBool::new(false));
                    let stop_c = Arc::clone(&stop);
                    let ndi_c = Arc::clone(ndi);
                    let out_c = Arc::clone(&out);
                    let join = thread::spawn(move || find_loop(ndi_c, stop_c, out_c));
                    finder = Some(LiveFinder {
                        stop,
                        join: Some(join),
                    });
                } else if !active && let Some(mut f) = finder.take() {
                    f.stop.store(true, Ordering::Release);
                    if let Some(j) = f.join.take() {
                        let _ = j.join();
                    }
                }
            }
            StudioToHelper::Open {
                receiver,
                ndi_name,
                url_address,
                quality,
                sound,
                alpha,
                section,
            } => {
                let normal_bw = match quality {
                    NdiQuality::Full => BANDWIDTH_HIGHEST,
                    NdiQuality::LowBandwidth => BANDWIDTH_LOWEST,
                };
                let stop = Arc::new(AtomicBool::new(false));
                let bandwidth = Arc::new(AtomicI32::new(normal_bw));
                let stop_c = Arc::clone(&stop);
                let bw_c = Arc::clone(&bandwidth);
                let ndi_c = Arc::clone(ndi);
                let out_c = Arc::clone(&out);
                let join = thread::spawn(move || {
                    recv_loop(
                        ndi_c,
                        receiver,
                        ndi_name,
                        url_address,
                        bw_c,
                        sound,
                        alpha,
                        section,
                        stop_c,
                        out_c,
                    );
                });
                receivers.insert(
                    receiver,
                    LiveReceiver {
                        stop,
                        bandwidth,
                        normal_bandwidth: normal_bw,
                        join: Some(join),
                    },
                );
            }
            StudioToHelper::Bandwidth { receiver, video } => {
                if let Some(r) = receivers.get(&receiver) {
                    let bw = if video {
                        r.normal_bandwidth
                    } else {
                        BANDWIDTH_AUDIO_ONLY
                    };
                    r.bandwidth.store(bw, Ordering::Release);
                }
            }
            StudioToHelper::Close { receiver } => {
                if let Some(mut r) = receivers.remove(&receiver) {
                    r.stop.store(true, Ordering::Release);
                    if let Some(j) = r.join.take() {
                        let _ = j.join();
                    }
                }
            }
            StudioToHelper::Shutdown => break,
        }
        if receivers.is_empty() && finder.is_none() {
            if idle_since.get_or_insert_with(Instant::now).elapsed() >= IDLE_EXIT_AFTER {
                break;
            }
        } else {
            idle_since = None;
        }
    }

    if let Some(mut f) = finder.take() {
        f.stop.store(true, Ordering::Release);
        if let Some(j) = f.join.take() {
            let _ = j.join();
        }
    }
    for (_, mut r) in receivers {
        r.stop.store(true, Ordering::Release);
        if let Some(j) = r.join.take() {
            let _ = j.join();
        }
    }
}

fn find_loop(ndi: Arc<LoadedNdi>, stop: Arc<AtomicBool>, out: Arc<Mutex<BufWriter<io::Stdout>>>) {
    let table = ndi.table();
    let (Some(create), Some(wait), Some(get), Some(destroy)) = (
        table.find_create_v2,
        table.find_wait_for_sources,
        table.find_get_current_sources,
        table.find_destroy,
    ) else {
        return;
    };
    let settings = NdiFindCreate {
        show_local_sources: true,
        p_groups: std::ptr::null(),
        p_extra_ips: std::ptr::null(),
    };
    // SAFETY: `settings` is a valid `NdiFindCreate` struct.
    let handle = unsafe { create(&settings) };
    if handle.is_null() {
        return;
    }
    while !stop.load(Ordering::Acquire) {
        // SAFETY: `handle` is a valid NDI finder instance.
        unsafe {
            wait(handle, 500);
        }
        let mut count: u32 = 0;
        // SAFETY: `handle` is valid; `get` returns a pointer valid until the next call.
        let ptr = unsafe { get(handle, &mut count) };
        let mut sources = Vec::new();
        if !ptr.is_null() && count > 0 {
            // SAFETY: `ptr` points to `count` initialized `NdiSource` structs.
            let slice = unsafe { std::slice::from_raw_parts(ptr, count as usize) };
            for s in slice {
                if !s.p_ndi_name.is_null() {
                    // SAFETY: NDI guarantees NUL-terminated UTF-8 strings.
                    let name = unsafe { CStr::from_ptr(s.p_ndi_name) }
                        .to_string_lossy()
                        .into_owned();
                    let url = if s.p_url_address.is_null() {
                        String::new()
                    } else {
                        // SAFETY: NDI guarantees NUL-terminated UTF-8 strings.
                        unsafe { CStr::from_ptr(s.p_url_address) }
                            .to_string_lossy()
                            .into_owned()
                    };
                    sources.push(FoundSource { name, url });
                }
            }
        }
        if let Ok(mut w) = out.lock() {
            let _ = send_msg(&mut *w, &HelperToStudio::Found { sources });
        }
    }
    // SAFETY: destroying the finder created above.
    unsafe {
        destroy(handle);
    }
}

#[allow(clippy::too_many_arguments)]
fn recv_loop(
    ndi: Arc<LoadedNdi>,
    receiver_id: u64,
    ndi_name: String,
    url_address: Option<String>,
    bandwidth: Arc<AtomicI32>,
    sound: bool,
    alpha: bool,
    section_name: String,
    stop: Arc<AtomicBool>,
    out: Arc<Mutex<BufWriter<io::Stdout>>>,
) {
    let table = ndi.table();
    let (Some(create), Some(capture), Some(free_v), Some(free_a), Some(free_m), Some(destroy)) = (
        table.recv_create_v3,
        table.recv_capture_v3,
        table.recv_free_video_v2,
        table.recv_free_audio_v3,
        table.recv_free_metadata,
        table.recv_destroy,
    ) else {
        return;
    };
    let Ok(c_name) = CString::new(ndi_name) else {
        return;
    };
    let c_url = url_address.and_then(|u| CString::new(u).ok());
    let mut active_bw = bandwidth.load(Ordering::Acquire);

    let make_recv = |bw: i32| {
        let cfg = NdiRecvCreateV3 {
            source_to_connect_to: NdiSource {
                p_ndi_name: c_name.as_ptr(),
                p_url_address: c_url.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
            },
            color_format: if alpha {
                COLOR_FORMAT_RGBX_RGBA
            } else {
                COLOR_FORMAT_FASTEST
            },
            bandwidth: bw,
            allow_video_fields: false,
            p_ndi_recv_name: std::ptr::null(),
        };
        // SAFETY: `cfg` and its C strings live across `recv_create_v3`.
        unsafe { create(&cfg) }
    };

    let mut handle = make_recv(active_bw);
    if handle.is_null() {
        return;
    }

    let init_cap = rbs_ndi_shm::default_picture_capacity(alpha);
    let Ok(sec) = NdiSection::open(&section_name, init_cap) else {
        // SAFETY: destroying the receiver handle created above.
        unsafe {
            destroy(handle);
        }
        return;
    };

    let mut conv_buf = vec![0u8; sec.picture_capacity()];
    let mut audio_buf = vec![0.0_f32; 16_384];
    let mut last_beat = Instant::now();
    let mut announced = false;
    let mut pic_seq = 0_u64;
    let mut snd_seq = 0_u64;

    while !stop.load(Ordering::Acquire) {
        if last_beat.elapsed() >= HEARTBEAT_PERIOD {
            sec.beat_heartbeat();
            last_beat = Instant::now();
        }
        let wanted_bw = bandwidth.load(Ordering::Acquire);
        if wanted_bw != active_bw {
            // SAFETY: destroy old receiver before opening with new bandwidth mode.
            unsafe {
                destroy(handle);
            }
            active_bw = wanted_bw;
            handle = make_recv(active_bw);
            if handle.is_null() {
                break;
            }
        }
        let mut vf = NdiVideoFrameV2::default();
        let mut af = NdiAudioFrameV3::default();
        let mut mf = NdiMetadataFrame::default();
        // SAFETY: valid receiver handle and stack-allocated frame structs.
        let kind = unsafe { capture(handle, &mut vf, &mut af, &mut mf, 25) };
        match kind {
            FRAME_TYPE_VIDEO if !vf.p_data.is_null() && vf.xres > 0 && vf.yres > 0 => {
                handle_video_frame(
                    &vf,
                    receiver_id,
                    &mut announced,
                    &mut pic_seq,
                    &mut conv_buf,
                    &sec,
                    &out,
                );
                // SAFETY: freeing frame returned by `recv_capture_v3`.
                unsafe {
                    free_v(handle, &vf);
                }
            }
            FRAME_TYPE_AUDIO
                if sound && !af.p_data.is_null() && af.no_channels > 0 && af.no_samples > 0 =>
            {
                handle_audio_frame(&af, &mut snd_seq, &mut audio_buf, &sec);
                // SAFETY: freeing audio frame returned by `recv_capture_v3`.
                unsafe {
                    free_a(handle, &af);
                }
            }
            FRAME_TYPE_AUDIO => {
                // SAFETY: freeing unused audio frame.
                unsafe {
                    free_a(handle, &af);
                }
            }
            FRAME_TYPE_METADATA => {
                // SAFETY: freeing metadata frame.
                unsafe {
                    free_m(handle, &mf);
                }
            }
            _ => {}
        }
    }
    // SAFETY: destroying the receiver handle.
    unsafe {
        destroy(handle);
    }
}

fn handle_video_frame(
    vf: &NdiVideoFrameV2,
    receiver_id: u64,
    announced: &mut bool,
    pic_seq: &mut u64,
    conv_buf: &mut [u8],
    sec: &NdiSection,
    out: &Arc<Mutex<BufWriter<io::Stdout>>>,
) {
    let w = vf.xres as u32;
    let h = vf.yres as u32;
    if !*announced {
        *announced = true;
        if let Ok(mut writer) = out.lock() {
            let _ = send_msg(
                &mut *writer,
                &HelperToStudio::Opened {
                    receiver: receiver_id,
                    width: w,
                    height: h,
                },
            );
        }
    }
    let matrix = color_matrix_for_height(h);
    let stride = vf.line_stride_in_bytes.max(0) as usize;
    let (layout, out_stride, written) = match vf.fourcc {
        FOURCC_UYVY => {
            let src_len = stride.saturating_mul(h as usize);
            // SAFETY: NDI guarantees `p_data` holds `stride * yres` bytes until freed.
            let src = unsafe { std::slice::from_raw_parts(vf.p_data, src_len) };
            let n = uyvy_to_nv12(src, stride, w as usize, h as usize, conv_buf);
            (PixelLayout::Nv12, w, n)
        }
        FOURCC_UYVA => {
            let src_len = stride
                .saturating_mul(h as usize)
                .saturating_add((w as usize).saturating_mul(h as usize));
            // SAFETY: NDI guarantees `p_data` holds UYVY + alpha plane until freed.
            let src = unsafe { std::slice::from_raw_parts(vf.p_data, src_len) };
            let n = uyva_to_rgba8(src, stride, w as usize, h as usize, matrix, conv_buf);
            (PixelLayout::Rgba8, w * 4, n)
        }
        FOURCC_RGBA | FOURCC_RGBX => {
            let row = (w as usize) * 4;
            let total = row * (h as usize);
            if total <= conv_buf.len() && stride >= row {
                for y in 0..(h as usize) {
                    // SAFETY: row is within NDI video buffer.
                    let s = unsafe { std::slice::from_raw_parts(vf.p_data.add(y * stride), row) };
                    conv_buf[y * row..(y + 1) * row].copy_from_slice(s);
                }
                (PixelLayout::Rgba8, w * 4, total)
            } else {
                (PixelLayout::Rgba8, w * 4, 0)
            }
        }
        FOURCC_NV12 => {
            let total = stride.saturating_mul(h as usize * 3 / 2);
            if total <= conv_buf.len() {
                // SAFETY: NDI guarantees NV12 buffer size.
                let s = unsafe { std::slice::from_raw_parts(vf.p_data, total) };
                conv_buf[..total].copy_from_slice(s);
                (PixelLayout::Nv12, stride as u32, total)
            } else {
                (PixelLayout::Nv12, w, 0)
            }
        }
        _ => (PixelLayout::Nv12, w, 0),
    };
    if written > 0 {
        *pic_seq += 1;
        let (anum, aden) = aspect_ratio(vf.picture_aspect_ratio);
        let meta = RawPictureMeta {
            seq: *pic_seq,
            timestamp_ns: vf.timestamp.saturating_mul(100),
            timecode_ns: vf.timecode.saturating_mul(100),
            width: w,
            height: h,
            stride: out_stride,
            format: layout as u32,
            matrix: matrix as u32,
            range: NDI_YUV_RANGE as u32,
            aspect_num: anum,
            aspect_den: aden,
            len: written as u32,
        };
        let _ = sec.write_picture(meta, &conv_buf[..written]);
    }
}

fn handle_audio_frame(
    af: &NdiAudioFrameV3,
    snd_seq: &mut u64,
    audio_buf: &mut Vec<f32>,
    sec: &NdiSection,
) {
    let ch = af.no_channels as usize;
    let frames = af.no_samples as usize;
    let cstride = af.channel_stride_bytes_or_default(frames);
    let total_samples = ch.saturating_mul(frames);
    if total_samples > audio_buf.len() {
        audio_buf.resize(total_samples, 0.0);
    }
    let src_len = cstride.saturating_mul(ch);
    // SAFETY: NDI guarantees planar audio buffer lives until `recv_free_audio_v3`.
    let src = unsafe { std::slice::from_raw_parts(af.p_data, src_len) };
    let written = planar_f32_to_interleaved(src, ch, frames, cstride, audio_buf);
    if written > 0 {
        let sample_rate = af.sample_rate.max(0) as u32;
        let base_ts_ns = if af.timestamp == NDI_RECV_TIMESTAMP_UNDEFINED {
            NDI_RECV_TIMESTAMP_UNDEFINED
        } else {
            af.timestamp.saturating_mul(100)
        };
        write_sound_chunks(
            &audio_buf[..written],
            ch,
            sample_rate,
            base_ts_ns,
            snd_seq,
            sec,
        );
    }
}

/// Splits an interleaved `f32` audio frame into slot-sized chunks so blocks larger than
/// `sec.sound_capacity()` (e.g. 4-channel 100 ms blocks from NDI Test Patterns = 76.8 KiB)
/// are never dropped by the 64 KiB shared-memory slot limit.
fn write_sound_chunks(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    base_ts_ns: i64,
    snd_seq: &mut u64,
    sec: &NdiSection,
) {
    if channels == 0 {
        return;
    }
    let total_frames = samples.len() / channels;
    let bytes_per_frame = channels.saturating_mul(4);
    let max_frames = sec.sound_capacity() / bytes_per_frame.max(1);
    if total_frames == 0 || max_frames == 0 {
        return;
    }
    let mut offset = 0;
    while offset < total_frames {
        let chunk_frames = (total_frames - offset).min(max_frames);
        let start = offset * channels;
        let end = start + chunk_frames * channels;
        let ts_ns = if base_ts_ns == NDI_RECV_TIMESTAMP_UNDEFINED || sample_rate == 0 {
            base_ts_ns
        } else {
            let delta = (offset as u128 * 1_000_000_000 / u128::from(sample_rate)) as i64;
            base_ts_ns.saturating_add(delta)
        };
        *snd_seq += 1;
        let smeta = RawSoundMeta {
            seq: *snd_seq,
            timestamp_ns: ts_ns,
            sample_rate,
            channels: channels as u32,
            frames: chunk_frames as u32,
            len: ((chunk_frames * channels) * 4) as u32,
        };
        let _ = sec.write_sound(smeta, &samples[start..end]);
        offset += chunk_frames;
    }
}

trait AudioStrideExt {
    fn channel_stride_bytes_or_default(&self, frames: usize) -> usize;
}

impl AudioStrideExt for NdiAudioFrameV3 {
    fn channel_stride_bytes_or_default(&self, frames: usize) -> usize {
        if self.channel_stride_in_bytes > 0 {
            self.channel_stride_in_bytes as usize
        } else {
            frames * 4
        }
    }
}

fn aspect_ratio(par: f32) -> (u32, u32) {
    if !par.is_finite() || par <= 0.0 {
        return (0, 0);
    }
    let num = (par * 1000.0).round().clamp(1.0, 100_000.0) as u32;
    (num, 1000)
}

fn send_msg(out: &mut impl Write, msg: &HelperToStudio) -> io::Result<()> {
    let payload = encode_helper(msg)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    write_frame(out, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_audio_block_is_chunked_into_slot_sized_writes() {
        let mut sec = NdiSection::create(4096).expect("create section");
        // 4800 frames * 4 channels * 4 bytes = 76,800 bytes > 65,536 byte default slot.
        let ch = 4usize;
        let frames = 4800usize;
        let samples: Vec<f32> = (0..(frames * ch))
            .map(|i| (i % 100) as f32 / 100.0)
            .collect();
        let mut seq = 0u64;
        write_sound_chunks(&samples, ch, 48_000, 1_000_000_000, &mut seq, &sec);
        assert_eq!(seq, 2);

        let c1 = sec.read_next_sound().expect("first chunk");
        assert_eq!(c1.meta.seq, 1);
        assert_eq!(c1.meta.frames, 4096);
        assert_eq!(c1.meta.channels, 4);
        assert_eq!(c1.meta.timestamp_ns, 1_000_000_000);

        let c2 = sec.read_next_sound().expect("second chunk");
        assert_eq!(c2.meta.seq, 2);
        assert_eq!(c2.meta.frames, 704);
        assert_eq!(c2.meta.channels, 4);
        let expected_ts = 1_000_000_000 + (4096u128 * 1_000_000_000 / 48_000) as i64;
        assert_eq!(c2.meta.timestamp_ns, expected_ts);
        assert!(sec.read_next_sound().is_none());
    }
}
