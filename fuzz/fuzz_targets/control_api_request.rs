//! The control API's request reader on any text: a typed error or a request, and a
//! request writes back to params that read to the same request.

#![no_main]

use libfuzzer_sys::fuzz_target;
use rbs_api::codec::{Codec, JsonCodec};
use serde_json::json;

fuzz_target!(|text: &str| {
    let codec = JsonCodec;
    if let Ok(incoming) = codec.decode(text) {
        let wire = serde_json::to_value(&incoming.request).expect("a request encodes");
        let method = wire.get("method").cloned().unwrap_or_default();
        let params = wire.get("params").cloned().unwrap_or_default();
        let again = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let back = codec
            .decode(&again.to_string())
            .expect("a written request reads");
        assert_eq!(back.request, incoming.request);
    }
});
