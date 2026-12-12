//! The guest share's transport factory (peer-port.md, "Share transport"): the studio
//! starts a guest share as an output to `rbs-guest://<session id>`, and this factory
//! opens the media path of that sharing session of this process. The URL names a
//! session only; nothing about the peer is in it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use rbs_core::capability::{CapabilitySet, CapabilityValue};
use rbs_core::media::CodecId;
use rbs_core::registry::{AdapterFactory, AdapterId, ProbeError};
use rbs_peer::SessionId;
use rbs_transport::caps;
use rbs_transport::{CreateError, Transport, TransportConfig, TransportFactory};

use crate::link::WebRtcMedia;

/// The registry id of [`GuestShareTransports`].
pub const SHARE_TRANSPORT_ID: &str = "org.rbs.transport.guest-share";
/// The URL scheme of a guest share output.
pub const SHARE_SCHEME: &str = "rbs-guest";

/// The sharing sessions of one [`WebRtcPeerFactory`](crate::WebRtcPeerFactory), by
/// session id. Weak: a closed session's media goes away with it.
#[derive(Debug, Default)]
pub(crate) struct Shares {
    sessions: Mutex<Vec<(SessionId, Weak<WebRtcMedia>)>>,
}

impl Shares {
    fn lock(&self) -> MutexGuard<'_, Vec<(SessionId, Weak<WebRtcMedia>)>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds a sharing session; drops entries whose session is gone.
    pub(crate) fn add(&self, id: SessionId, media: &Arc<WebRtcMedia>) {
        let mut sessions = self.lock();
        sessions.retain(|(_, m)| m.strong_count() > 0);
        sessions.push((id, Arc::downgrade(media)));
    }

    fn find(&self, id: &str) -> Option<Arc<WebRtcMedia>> {
        self.lock()
            .iter()
            .find(|(s, _)| s.to_string() == id)
            .and_then(|(_, m)| m.upgrade())
    }
}

/// The option that carries a share's start and highest bitrate in bit/s (ADR-0205
/// decision 6): the bandwidth estimate starts from it and probes up to it.
pub const START_BPS_OPTION: &str = "start_bps";

fn start_bps(config: &TransportConfig) -> Option<u64> {
    config
        .adapter_options
        .iter()
        .find(|(k, _)| k == START_BPS_OPTION)
        .and_then(|(_, v)| v.parse().ok())
        .filter(|bps| *bps > 0)
}

/// The URL of the output that sends sharing session `id`.
pub fn share_url(id: SessionId) -> String {
    format!("{SHARE_SCHEME}://{id}")
}

/// Opens a sharing session's media path as an output transport. Made by
/// [`WebRtcPeerFactory::share_transports`](crate::WebRtcPeerFactory::share_transports)
/// and registered in the transport registry by the composition root.
#[derive(Debug, Clone)]
pub struct GuestShareTransports {
    shares: Arc<Shares>,
}

impl GuestShareTransports {
    pub(crate) fn new(shares: Arc<Shares>) -> Self {
        Self { shares }
    }
}

impl AdapterFactory for GuestShareTransports {
    fn id(&self) -> AdapterId {
        AdapterId::new(SHARE_TRANSPORT_ID)
    }

    fn display_name(&self) -> &str {
        "Guest share"
    }

    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new()
            .with(
                caps::SCHEMES,
                CapabilityValue::Set(vec![SHARE_SCHEME.to_owned()]),
            )
            .with(
                caps::INPUT,
                CapabilityValue::Set(vec![caps::INPUT_PACKETS.to_owned()]),
            )
            .with(
                caps::CODECS,
                CapabilityValue::Set(vec![
                    CodecId::H264.as_str().to_owned(),
                    CodecId::Opus.as_str().to_owned(),
                ]),
            )
            .with(caps::RECONNECT, CapabilityValue::Flag(false))
            .with(caps::BANDWIDTH_ESTIMATE, CapabilityValue::Flag(true)))
    }
}

impl TransportFactory for GuestShareTransports {
    fn create(&self, config: &TransportConfig) -> Result<Box<dyn Transport>, CreateError> {
        let id = config
            .url
            .strip_prefix(SHARE_SCHEME)
            .and_then(|rest| rest.strip_prefix("://"))
            .ok_or_else(|| CreateError::Unsupported {
                what: "URL scheme (this adapter sends to rbs-guest:// URLs)".into(),
            })?;
        let media = self
            .shares
            .find(id)
            .ok_or_else(|| CreateError::InvalidConfig("no such guest share".into()))?;
        let transport = WebRtcMedia::transport(&media.handle())
            .ok_or_else(|| CreateError::InvalidConfig("guest share already sent".into()))?;
        if let Some(bps) = start_bps(config) {
            media
                .desired_bps
                .store(bps, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(Box::new(transport))
    }
}

/// The URL scheme of a return output (ADR-0206 decision 6).
pub const RETURN_SCHEME: &str = "rbs-guest-return";
/// The registry id of [`ReturnTransports`].
pub const RETURN_TRANSPORT_ID: &str = "org.rbs.transport.guest-return";

/// The URL of the output that sends the return of the host's pairing `id`.
pub fn return_url(id: SessionId) -> String {
    format!("{RETURN_SCHEME}://{id}")
}

/// The host's own pairings, by session id, whose return media an output may open.
/// The host registers a pairing once it is connected, with the session's real id
/// (a same-network pairing learns it from the share's offer), and the output
/// `rbs-guest-return://<id>` then takes the session's transport once. Weak: a closed
/// session's media goes away with it.
#[derive(Debug, Default, Clone)]
pub struct ReturnTransports {
    sessions: Arc<Shares>,
}

impl ReturnTransports {
    /// A registry with no pairings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes the return media of the pairing `id` (its `PeerSession::media`) available
    /// to a return output. `false` when the handle is not this adapter's.
    pub fn register(&self, id: SessionId, handle: &rbs_peer::MediaHandle) -> bool {
        match handle.downcast::<WebRtcMedia>() {
            Some(media) => {
                self.sessions.add(id, &media);
                true
            }
            None => false,
        }
    }
}

impl AdapterFactory for ReturnTransports {
    fn id(&self) -> AdapterId {
        AdapterId::new(RETURN_TRANSPORT_ID)
    }

    fn display_name(&self) -> &str {
        "Guest return"
    }

    fn probe(&self) -> Result<CapabilitySet, ProbeError> {
        Ok(CapabilitySet::new()
            .with(
                caps::SCHEMES,
                CapabilityValue::Set(vec![RETURN_SCHEME.to_owned()]),
            )
            .with(
                caps::INPUT,
                CapabilityValue::Set(vec![caps::INPUT_PACKETS.to_owned()]),
            )
            .with(
                caps::CODECS,
                CapabilityValue::Set(vec![
                    CodecId::H264.as_str().to_owned(),
                    CodecId::Opus.as_str().to_owned(),
                ]),
            )
            .with(caps::RECONNECT, CapabilityValue::Flag(false))
            .with(caps::BANDWIDTH_ESTIMATE, CapabilityValue::Flag(true)))
    }
}

impl TransportFactory for ReturnTransports {
    fn create(&self, config: &TransportConfig) -> Result<Box<dyn Transport>, CreateError> {
        let id = config
            .url
            .strip_prefix(RETURN_SCHEME)
            .and_then(|rest| rest.strip_prefix("://"))
            .ok_or_else(|| CreateError::Unsupported {
                what: "URL scheme (this adapter sends to rbs-guest-return:// URLs)".into(),
            })?;
        let media = self
            .sessions
            .find(id)
            .ok_or_else(|| CreateError::InvalidConfig("no such guest pairing".into()))?;
        let transport = WebRtcMedia::transport(&media.handle())
            .ok_or_else(|| CreateError::InvalidConfig("guest return already open".into()))?;
        Ok(Box::new(transport))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbs_transport::TransportInput;

    fn id(seed: u8) -> SessionId {
        SessionId::new([seed; 16]).unwrap()
    }

    #[test]
    fn a_share_is_opened_once_and_only_while_its_session_lives() {
        let shares = Arc::new(Shares::default());
        let factory = GuestShareTransports::new(Arc::clone(&shares));
        let media = WebRtcMedia::new();
        shares.add(id(1), &media);
        let config = TransportConfig::new(share_url(id(1)), TransportInput::Packets);
        let first = factory.create(&config);
        assert!(first.is_ok());
        assert!(factory.create(&config).is_err(), "handed out once");
        drop(first);
        assert!(factory.create(&config).is_ok(), "given back when dropped");
        assert!(
            factory
                .create(&TransportConfig::new(
                    share_url(id(2)),
                    TransportInput::Packets
                ))
                .is_err()
        );
        let other = WebRtcMedia::new();
        shares.add(id(3), &other);
        drop(other);
        assert!(
            factory
                .create(&TransportConfig::new(
                    share_url(id(3)),
                    TransportInput::Packets
                ))
                .is_err(),
            "gone with its session"
        );
        assert!(
            factory
                .create(&TransportConfig::new("rtmp://x/y", TransportInput::Packets))
                .is_err()
        );
    }

    #[test]
    fn a_return_is_opened_once_by_its_pairings_id() {
        let returns = ReturnTransports::new();
        let media = WebRtcMedia::new();
        assert!(returns.register(id(7), &media.handle()));
        let url = |n| TransportConfig::new(return_url(id(n)), TransportInput::Packets);
        let first = returns.create(&url(7));
        assert!(first.is_ok());
        assert!(returns.create(&url(7)).is_err(), "handed out once");
        drop(first);
        // A return opened again (its picture turned on or off) gets the ring back.
        assert!(returns.create(&url(7)).is_ok(), "given back when dropped");
        assert!(returns.create(&url(8)).is_err());
        assert!(
            returns
                .create(&TransportConfig::new(
                    share_url(id(7)),
                    TransportInput::Packets
                ))
                .is_err(),
            "a share URL is not a return URL"
        );
    }
}
