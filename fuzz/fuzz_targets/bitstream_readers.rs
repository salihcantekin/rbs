//! The extradata and AMF0 readers the FLV and fMP4 muxers and the RTMP transport run
//! on bytes from encoders and servers: typed errors, never a panic or an endless walk.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rbs_media_format::aac::AudioSpecificConfig;
use rbs_media_format::amf0;
use rbs_media_format::av1::Av1Config;
use rbs_media_format::avc::AvcConfig;
use rbs_media_format::hvcc::Hvcc;
use rbs_media_format::nal;

fuzz_target!(|data: &[u8]| {
    let _ = AudioSpecificConfig::parse(data);
    let _ = AvcConfig::parse(data);
    let mut out = Vec::new();
    let _ = AvcConfig::from_annexb(data, &mut out);
    let _ = Hvcc::parse(data);
    let _ = Av1Config::from_extradata(data);
    let _ = Av1Config::from_obus(data);
    let _ = amf0::decode_all(data);
    let _ = nal::annexb_units(data).count();
    for size in [1, 2, 4] {
        let _ = nal::length_prefixed_units(data, size)
            .take(data.len() + 1)
            .count();
    }
    out.clear();
    let _ = nal::annexb_to_length_prefixed(data, &mut out);
});
