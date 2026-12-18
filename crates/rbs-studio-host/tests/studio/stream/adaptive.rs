//! The stream's adaptive bitrate through the host (protocol 1.159, ADR-0090 decision
//! 5): the setting round-trips through the control API, and a stream whose encoder
//! cannot change its bitrate says why once and shows it in `protection.status`.

use super::delay::started;
use super::*;

#[test]
pub(super) fn a_stream_that_cannot_adapt_says_why_and_shows_it_in_protection_status() {
    let Some(gpu) = gpu() else { return };
    let keys = Arc::new(MemoryKeyStore::new());
    keys.write(ACCOUNT, &rbs_transport::Secret::new("live_abc"))
        .unwrap();
    let server = Arc::new(Server::default());
    let clock = TestClock::new();
    let (host, rx) = host(gpu, keys, Arc::clone(&server), &clock);
    let (api, mut c) = api_client(&host);
    add_display(&host, &rx);

    let mut adaptive = stream_settings();
    adaptive.adaptive_bitrate = true;
    host.send(Command::SetStreamProfile(adaptive));
    // A round trip through the window's queue: the profile is in before the call.
    crate::listed(&host, &rx, SourceKind::Screen);
    let got = c.call("settings.get", serde_json::json!({}));
    assert!(
        got.to_string().contains("\"adaptive_bitrate\":true"),
        "{got}"
    );

    host.send(crate::go_live(rbs_api::types::OutputTarget::Main));
    started(&rx);
    // The guard's round tells once why this stream keeps its bitrate: the test
    // encoder cannot change it while it runs.
    let told = next_while(
        &rx,
        || clock.advance(Duration::from_secs(1)),
        |u| match u {
            Update::Error(e) if e.english().contains("follow the network") => Some(e),
            Update::Failed(e) => panic!("the studio failed: {e}"),
            _ => None,
        },
    );
    assert!(told.english().contains("bitrate"), "{told}");
    let st = c.call("protection.status", serde_json::json!({}));
    let outputs = st["result"]["data"]["outputs"].as_array().unwrap();
    let live = outputs
        .iter()
        .find(|o| o["output"] == "stream")
        .unwrap_or_else(|| panic!("{st}"));
    assert!(live["bitrate"]["unavailable"].is_string(), "{st}");
    assert!(live["bitrate"].get("current_bps").is_none(), "{st}");
    drop(api);
}
