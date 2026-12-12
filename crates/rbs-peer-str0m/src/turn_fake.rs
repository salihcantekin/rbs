//! A fake TURN server for the simulated network (`sim_tests/relay.rs`): long-term
//! credentials, allocations, permissions, channels and forwarding, signed answers.

use std::net::{IpAddr, SocketAddr};

use super::*;

struct Alloc {
    client: SocketAddr,
    relayed: SocketAddr,
    permits: Vec<IpAddr>,
    channels: Vec<(u16, SocketAddr)>,
}

/// What the server sends.
pub(crate) enum Out {
    /// To a client (from the server's address).
    Client(Vec<u8>),
    /// From a relayed address to a peer.
    Peer {
        from: SocketAddr,
        to: SocketAddr,
        bytes: Vec<u8>,
    },
}

pub(crate) struct FakeTurn {
    pub(crate) server: SocketAddr,
    user: String,
    key: [u8; 16],
    allocs: Vec<Alloc>,
    next_port: u16,
    /// Datagrams forwarded each way, for the tests.
    pub(crate) forwarded: usize,
}

impl FakeTurn {
    pub(crate) fn new(server: SocketAddr, user: &str, password: &str) -> Self {
        let mut h = Md5::new();
        h.update(format!("{user}:sim:{password}").as_bytes());
        Self {
            server,
            user: user.to_owned(),
            key: h.finalize().into(),
            allocs: Vec::new(),
            next_port: 49_152,
            forwarded: 0,
        }
    }

    pub(crate) fn is_relayed(&self, addr: SocketAddr) -> bool {
        self.allocs.iter().any(|a| a.relayed == addr)
    }

    fn signed_ok(&self, req: &[u8], attrs: &Attrs<'_>) -> bool {
        let Some((offset, mac)) = attrs.integrity else {
            return false;
        };
        if attrs.get(ATTR_USERNAME) != Some(self.user.as_bytes()) {
            return false;
        }
        let Ok(mut h) = Hmac::<Sha1>::new_from_slice(&self.key) else {
            return false;
        };
        h.update(&req[0..2]);
        h.update(&((offset + 24 - HEADER_LEN) as u16).to_be_bytes());
        h.update(&req[4..offset]);
        h.verify_slice(mac).is_ok()
    }

    pub(crate) fn on_client(&mut self, client: SocketAddr, bytes: &[u8]) -> Option<Out> {
        if bytes.len() >= 4 && (0x40..0x50).contains(&bytes[0]) {
            let channel = u16::from_be_bytes([bytes[0], bytes[1]]);
            let len = usize::from(u16::from_be_bytes([bytes[2], bytes[3]]));
            let a = self.allocs.iter().find(|a| a.client == client)?;
            let &(_, peer) = a.channels.iter().find(|(c, _)| *c == channel)?;
            self.forwarded += 1;
            return Some(Out::Peer {
                from: a.relayed,
                to: peer,
                bytes: bytes.get(4..4 + len)?.to_vec(),
            });
        }
        if !is_stun(bytes) {
            return None;
        }
        let method = u16::from_be_bytes([bytes[0], bytes[1]]);
        let id: TransactionId = bytes[8..20].try_into().ok()?;
        let attrs = Attrs::of(bytes)?;
        if method == SEND_INDICATION {
            let a = self.allocs.iter().find(|a| a.client == client)?;
            let peer = address(attrs.get(ATTR_XOR_PEER_ADDRESS)?, Some(&id))?;
            if !a.permits.contains(&peer.ip()) {
                return None;
            }
            self.forwarded += 1;
            return Some(Out::Peer {
                from: a.relayed,
                to: peer,
                bytes: attrs.get(ATTR_DATA)?.to_vec(),
            });
        }
        if !self.signed_ok(bytes, &attrs) {
            let mut m = Message::new(method | ERROR, &id);
            m.attr(ATTR_ERROR_CODE, &[0, 0, 4, 1]);
            m.attr(ATTR_REALM, b"sim");
            m.attr(ATTR_NONCE, b"nonce");
            return Some(Out::Client(m.finish()));
        }
        let mut m = Message::new(method | SUCCESS, &id);
        match method {
            ALLOCATE => {
                if !self.allocs.iter().any(|a| a.client == client) {
                    self.next_port += 1;
                    self.allocs.push(Alloc {
                        client,
                        relayed: SocketAddr::new(self.server.ip(), self.next_port),
                        permits: Vec::new(),
                        channels: Vec::new(),
                    });
                }
                let relayed = self.allocs.iter().find(|a| a.client == client)?.relayed;
                m.xor_address(ATTR_XOR_RELAYED_ADDRESS, relayed, &id);
                m.attr(ATTR_LIFETIME, &600u32.to_be_bytes());
            }
            CREATE_PERMISSION | CHANNEL_BIND => {
                let peer = address(attrs.get(ATTR_XOR_PEER_ADDRESS)?, Some(&id))?;
                let a = self.allocs.iter_mut().find(|a| a.client == client)?;
                if !a.permits.contains(&peer.ip()) {
                    a.permits.push(peer.ip());
                }
                if method == CHANNEL_BIND {
                    let v = attrs.get(ATTR_CHANNEL_NUMBER)?;
                    let channel = u16::from_be_bytes([*v.first()?, *v.get(1)?]);
                    a.channels.retain(|(c, _)| *c != channel);
                    a.channels.push((channel, peer));
                }
            }
            _ => {}
        }
        m.integrity(&self.key);
        Some(Out::Client(m.finish()))
    }

    /// A datagram from `peer` to the relayed address `relayed`: to its client, as
    /// ChannelData when bound, else a Data indication; dropped without a permission.
    pub(crate) fn on_peer(
        &mut self,
        relayed: SocketAddr,
        peer: SocketAddr,
        bytes: &[u8],
    ) -> Option<(SocketAddr, Vec<u8>)> {
        let a = self.allocs.iter().find(|a| a.relayed == relayed)?;
        if !a.permits.contains(&peer.ip()) {
            return None;
        }
        self.forwarded += 1;
        if let Some((channel, _)) = a.channels.iter().find(|(_, p)| *p == peer) {
            let mut out = channel.to_be_bytes().to_vec();
            out.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
            out.extend_from_slice(bytes);
            return Some((a.client, out));
        }
        let id = [5u8; 12];
        let mut m = Message::new(DATA_INDICATION, &id);
        m.xor_address(ATTR_XOR_PEER_ADDRESS, peer, &id);
        m.attr(ATTR_DATA, bytes);
        Some((a.client, m.finish()))
    }
}
