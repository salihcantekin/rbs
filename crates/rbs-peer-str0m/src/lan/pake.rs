//! The share-number run of ADR-0203 decision 1, sans-IO: SPAKE2 on Ed25519 with the six
//! typed digits as the password, the context bound through HKDF-SHA256 and a
//! confirmation MAC over the transcript (the host's MAC first), then the share's offer
//! and the host's answer under one ChaCha20-Poly1305 key per direction.
//!
//! Wire: frames of a big-endian `u16` length and at most [`MAX_FRAME`] bytes.
//! Host → share: SPAKE2 message A. Share → host: message B. Host → share: host MAC.
//! Share → host: share MAC, then the sealed offer. Host → share: the sealed answer.

use std::time::{Duration, Instant};

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use spake2::{Ed25519Group, Identity, Password, Spake2};

/// The host's SPAKE2 identity (side A).
pub const HOST_ID: &[u8] = b"rbs-guest-host";
/// The share's SPAKE2 identity (side B).
pub const SHARE_ID: &[u8] = b"rbs-guest-share";
/// The context label every key and MAC is bound to.
const CONTEXT: &[u8] = b"rbs-guest-pair-v2";
/// The largest frame body, in bytes.
pub const MAX_FRAME: usize = 2048;
/// How long one run may take.
pub const RUN_TIMEOUT: Duration = Duration::from_secs(5);
/// Bytes of a random announcement id.
pub const ANNOUNCEMENT_LEN: usize = 8;
const MAC_LEN: usize = 32;

type HmacSha256 = Hmac<Sha256>;

/// Why a run ended without a result. Every one of them counts as a failed attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunError {
    /// A frame of length 0 or over [`MAX_FRAME`], or a message of the wrong size.
    Framing,
    /// The peer's confirmation MAC is wrong: the digits differ (or someone guessed).
    WrongNumber,
    /// SPAKE2 or a sealed frame did not check out.
    Crypto,
    /// The run took longer than [`RUN_TIMEOUT`].
    TimedOut,
    /// Bytes arrived after the run had ended, or the peer spoke out of turn.
    Order,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    AwaitSpake,
    AwaitHostMac,
    AwaitShareMac,
    AwaitOffer,
    NeedAnswer,
    AwaitAnswer,
    Done,
    Failed(RunError),
}

struct Keys {
    mac_host: [u8; MAC_LEN],
    mac_share: [u8; MAC_LEN],
    seal: ChaCha20Poly1305,
    open: ChaCha20Poly1305,
}

/// One run, on either side.
pub struct Run {
    host: bool,
    context: Vec<u8>,
    spake: Option<Spake2<Ed25519Group>>,
    own_message: Vec<u8>,
    transcript: Vec<u8>,
    keys: Option<Keys>,
    inbox: Vec<u8>,
    outbox: Vec<u8>,
    sent: u64,
    received: u64,
    step: Step,
    offer: Option<Vec<u8>>,
    answer: Option<Vec<u8>>,
    deadline: Instant,
}

/// The six digits as the SPAKE2 password: `0` to `999_999`, written with leading zeros.
fn password(number: u32) -> Password {
    Password::new(format!("{:06}", number % 1_000_000))
}

impl Run {
    /// The host's side of a run for the typed `number` against the share that answered
    /// with `announcement`. Its first frame is queued at once.
    pub fn host(number: u32, announcement: [u8; ANNOUNCEMENT_LEN], now: Instant) -> Self {
        let (spake, message) = Spake2::<Ed25519Group>::start_a(
            &password(number),
            &Identity::new(HOST_ID),
            &Identity::new(SHARE_ID),
        );
        let mut run = Self::new(true, announcement, spake, message, now);
        let first = run.own_message.clone();
        run.frame(&first);
        run
    }

    /// The share's side of a run for its shown `number`, with the `offer` (compact code
    /// text) it hands over once the host has proven the number.
    pub fn share(
        number: u32,
        announcement: [u8; ANNOUNCEMENT_LEN],
        offer: Vec<u8>,
        now: Instant,
    ) -> Self {
        let (spake, message) = Spake2::<Ed25519Group>::start_b(
            &password(number),
            &Identity::new(HOST_ID),
            &Identity::new(SHARE_ID),
        );
        let mut run = Self::new(false, announcement, spake, message, now);
        run.offer = Some(offer);
        run
    }

    fn new(
        host: bool,
        announcement: [u8; ANNOUNCEMENT_LEN],
        spake: Spake2<Ed25519Group>,
        own_message: Vec<u8>,
        now: Instant,
    ) -> Self {
        let mut context = Vec::with_capacity(CONTEXT.len() + 8 + 14 + 15);
        context.extend_from_slice(CONTEXT);
        context.extend_from_slice(&announcement);
        context.extend_from_slice(HOST_ID);
        context.extend_from_slice(SHARE_ID);
        Self {
            host,
            transcript: context.clone(),
            context,
            spake: Some(spake),
            own_message,
            keys: None,
            inbox: Vec::new(),
            outbox: Vec::new(),
            sent: 0,
            received: 0,
            step: Step::AwaitSpake,
            offer: None,
            answer: None,
            deadline: now + RUN_TIMEOUT,
        }
    }

    /// Bytes to write to the stream (empty when there is nothing).
    pub fn take_outgoing(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.outbox)
    }

    /// Feeds bytes read from the stream. An error is final.
    pub fn receive(&mut self, bytes: &[u8], now: Instant) -> Result<(), RunError> {
        self.check_time(now)?;
        match self.step {
            Step::Failed(e) => return Err(e),
            Step::Done => return Err(RunError::Order),
            _ => {}
        }
        self.inbox.extend_from_slice(bytes);
        while let Some(frame) = self.next_frame()? {
            if let Err(e) = self.on_frame(&frame) {
                self.step = Step::Failed(e);
                return Err(e);
            }
        }
        Ok(())
    }

    /// Ends the run with [`RunError::TimedOut`] once its deadline has passed.
    pub fn check_time(&mut self, now: Instant) -> Result<(), RunError> {
        if now >= self.deadline && !self.is_done() && !matches!(self.step, Step::Failed(_)) {
            self.step = Step::Failed(RunError::TimedOut);
        }
        match self.step {
            Step::Failed(e) => Err(e),
            _ => Ok(()),
        }
    }

    /// The host: the share's offer, once it arrived and checked out.
    pub fn offer(&self) -> Option<&[u8]> {
        if self.host {
            self.offer.as_deref()
        } else {
            None
        }
    }

    /// The share: the host's answer, once it arrived and checked out.
    pub fn answer(&self) -> Option<&[u8]> {
        self.answer.as_deref()
    }

    /// True once both SPAKE2 messages are in: from here on a failed run means the
    /// numbers differ, not that the network dropped the run.
    pub fn has_keys(&self) -> bool {
        self.keys.is_some()
    }

    /// True once this side has nothing more to send or receive.
    pub fn is_done(&self) -> bool {
        self.step == Step::Done
    }

    /// The host sends its answer, after [`Run::offer`] gave the offer.
    pub fn send_answer(&mut self, answer: &[u8]) -> Result<(), RunError> {
        if !self.host || self.step != Step::NeedAnswer {
            return Err(RunError::Order);
        }
        self.seal(answer)?;
        self.step = Step::Done;
        Ok(())
    }

    fn frame(&mut self, body: &[u8]) {
        // Bodies are at most MAX_FRAME (checked by every caller), so the length fits.
        let len = u16::try_from(body.len()).unwrap_or(u16::MAX);
        self.outbox.extend_from_slice(&len.to_be_bytes());
        self.outbox.extend_from_slice(body);
    }

    fn next_frame(&mut self) -> Result<Option<Vec<u8>>, RunError> {
        if self.inbox.len() < 2 {
            return Ok(None);
        }
        let len = usize::from(u16::from_be_bytes([self.inbox[0], self.inbox[1]]));
        if len == 0 || len > MAX_FRAME {
            self.step = Step::Failed(RunError::Framing);
            return Err(RunError::Framing);
        }
        if self.inbox.len() < 2 + len {
            return Ok(None);
        }
        let frame = self.inbox[2..2 + len].to_vec();
        self.inbox.drain(..2 + len);
        Ok(Some(frame))
    }

    fn on_frame(&mut self, frame: &[u8]) -> Result<(), RunError> {
        match (self.step, self.host) {
            (Step::AwaitSpake, host) => self.on_spake(frame, host),
            (Step::AwaitHostMac, false) => {
                self.verify(frame, true)?;
                let mac = self.mac(false)?;
                self.frame(&mac);
                let offer = self.offer.clone().unwrap_or_default();
                self.seal(&offer)?;
                self.step = Step::AwaitAnswer;
                Ok(())
            }
            (Step::AwaitShareMac, true) => {
                self.verify(frame, false)?;
                self.step = Step::AwaitOffer;
                Ok(())
            }
            (Step::AwaitOffer, true) => {
                self.offer = Some(self.open(frame)?);
                self.step = Step::NeedAnswer;
                Ok(())
            }
            (Step::AwaitAnswer, false) => {
                self.answer = Some(self.open(frame)?);
                self.step = Step::Done;
                Ok(())
            }
            _ => Err(RunError::Order),
        }
    }

    fn on_spake(&mut self, peer: &[u8], host: bool) -> Result<(), RunError> {
        if peer.len() != self.own_message.len() {
            return Err(RunError::Framing);
        }
        let spake = self.spake.take().ok_or(RunError::Order)?;
        let key = spake.finish(peer).map_err(|_| RunError::Crypto)?;
        let (a, b) = if host {
            (self.own_message.clone(), peer.to_vec())
        } else {
            (peer.to_vec(), self.own_message.clone())
        };
        self.transcript.extend_from_slice(&a);
        self.transcript.extend_from_slice(&b);
        self.keys = Some(self.derive(&key)?);
        if host {
            let mac = self.mac(true)?;
            self.frame(&mac);
            self.step = Step::AwaitShareMac;
        } else {
            let own = self.own_message.clone();
            self.frame(&own);
            self.step = Step::AwaitHostMac;
        }
        Ok(())
    }

    fn derive(&self, key: &[u8]) -> Result<Keys, RunError> {
        let hkdf = Hkdf::<Sha256>::new(None, key);
        let expand = |label: &[u8]| -> Result<[u8; 32], RunError> {
            let mut out = [0u8; 32];
            hkdf.expand_multi_info(&[&self.context, label], &mut out)
                .map_err(|_| RunError::Crypto)?;
            Ok(out)
        };
        let to_share = Key::from(expand(b"key host to share")?);
        let to_host = Key::from(expand(b"key share to host")?);
        let (seal, open) = if self.host {
            (to_share, to_host)
        } else {
            (to_host, to_share)
        };
        Ok(Keys {
            mac_host: expand(b"mac host")?,
            mac_share: expand(b"mac share")?,
            seal: ChaCha20Poly1305::new(&seal),
            open: ChaCha20Poly1305::new(&open),
        })
    }

    fn mac_of(&self, of_host: bool) -> Result<HmacSha256, RunError> {
        let keys = self.keys.as_ref().ok_or(RunError::Order)?;
        let key = if of_host {
            &keys.mac_host
        } else {
            &keys.mac_share
        };
        let mut mac = HmacSha256::new_from_slice(key).map_err(|_| RunError::Crypto)?;
        mac.update(if of_host { b"host" } else { b"share" });
        mac.update(&self.transcript);
        Ok(mac)
    }

    fn mac(&self, of_host: bool) -> Result<Vec<u8>, RunError> {
        Ok(self.mac_of(of_host)?.finalize().into_bytes().to_vec())
    }

    fn verify(&self, given: &[u8], of_host: bool) -> Result<(), RunError> {
        if given.len() != MAC_LEN {
            return Err(RunError::Framing);
        }
        // Constant-time comparison.
        self.mac_of(of_host)?
            .verify_slice(given)
            .map_err(|_| RunError::WrongNumber)
    }

    fn nonce(counter: u64) -> Nonce {
        let mut n = [0u8; 12];
        n[4..].copy_from_slice(&counter.to_be_bytes());
        Nonce::from(n)
    }

    fn seal(&mut self, plain: &[u8]) -> Result<(), RunError> {
        let keys = self.keys.as_ref().ok_or(RunError::Order)?;
        let sealed = keys
            .seal
            .encrypt(&Self::nonce(self.sent), plain)
            .map_err(|_| RunError::Crypto)?;
        if sealed.len() > MAX_FRAME {
            return Err(RunError::Framing);
        }
        self.sent += 1;
        self.frame(&sealed);
        Ok(())
    }

    fn open(&mut self, sealed: &[u8]) -> Result<Vec<u8>, RunError> {
        let keys = self.keys.as_ref().ok_or(RunError::Order)?;
        let plain = keys
            .open
            .decrypt(&Self::nonce(self.received), sealed)
            .map_err(|_| RunError::Crypto)?;
        self.received += 1;
        Ok(plain)
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    const ANN: [u8; 8] = [7; 8];

    /// Moves bytes both ways until neither side has anything to send.
    fn exchange(host: &mut Run, share: &mut Run, now: Instant) -> Result<(), RunError> {
        loop {
            let to_share = host.take_outgoing();
            let to_host = share.take_outgoing();
            if to_share.is_empty() && to_host.is_empty() {
                return Ok(());
            }
            if !to_share.is_empty() {
                share.receive(&to_share, now)?;
            }
            if !to_host.is_empty() {
                host.receive(&to_host, now)?;
            }
        }
    }

    #[test]
    fn the_same_number_hands_over_the_offer_and_the_answer() {
        let now = Instant::now();
        let mut host = Run::host(48_291, ANN, now);
        let mut share = Run::share(48_291, ANN, b"RBS2OFFER".to_vec(), now);
        exchange(&mut host, &mut share, now).unwrap();
        assert_eq!(host.offer(), Some(&b"RBS2OFFER"[..]));
        host.send_answer(b"RBS2ANSWER").unwrap();
        exchange(&mut host, &mut share, now).unwrap();
        assert_eq!(share.answer(), Some(&b"RBS2ANSWER"[..]));
        assert!(host.is_done() && share.is_done());
    }

    #[test]
    fn a_wrong_number_is_caught_by_the_share_before_it_sends_anything_testable() {
        let now = Instant::now();
        let mut host = Run::host(111_111, ANN, now);
        let mut share = Run::share(111_112, ANN, b"secret offer".to_vec(), now);
        // A to share, B to host, host MAC to share: the share refuses it.
        share.receive(&host.take_outgoing(), now).unwrap();
        host.receive(&share.take_outgoing(), now).unwrap();
        assert_eq!(
            share.receive(&host.take_outgoing(), now),
            Err(RunError::WrongNumber)
        );
        // The share sent nothing after message B: no MAC, no offer.
        assert!(share.take_outgoing().is_empty());
        assert_eq!(host.offer(), None);
    }

    #[test]
    fn a_different_announcement_does_not_pair() {
        let now = Instant::now();
        let mut host = Run::host(5, [1; 8], now);
        let mut share = Run::share(5, [2; 8], b"x".to_vec(), now);
        assert_eq!(
            exchange(&mut host, &mut share, now),
            Err(RunError::WrongNumber)
        );
    }

    #[test]
    fn a_run_times_out() {
        let now = Instant::now();
        let mut share = Run::share(5, ANN, b"x".to_vec(), now);
        assert_eq!(share.check_time(now + RUN_TIMEOUT), Err(RunError::TimedOut));
        assert_eq!(share.receive(&[0, 1, 2], now), Err(RunError::TimedOut));
    }

    #[test]
    fn bad_frames_end_the_run() {
        let now = Instant::now();
        let mut share = Run::share(5, ANN, b"x".to_vec(), now);
        assert_eq!(share.receive(&[0, 0], now), Err(RunError::Framing));
        let mut share = Run::share(5, ANN, b"x".to_vec(), now);
        assert_eq!(share.receive(&[0x08, 0x01], now), Err(RunError::Framing));
        let mut share = Run::share(5, ANN, b"x".to_vec(), now);
        assert_eq!(share.receive(&[0, 3, 1, 2, 3], now), Err(RunError::Framing));
        // Split frames are fine: one byte at a time.
        let mut host = Run::host(9, ANN, now);
        let mut share = Run::share(9, ANN, b"offer".to_vec(), now);
        for b in host.take_outgoing() {
            share.receive(&[b], now).unwrap();
        }
        assert!(!share.take_outgoing().is_empty());
    }

    #[test]
    fn a_tampered_offer_is_refused() {
        let now = Instant::now();
        let mut host = Run::host(42, ANN, now);
        let mut share = Run::share(42, ANN, b"offer".to_vec(), now);
        share.receive(&host.take_outgoing(), now).unwrap();
        host.receive(&share.take_outgoing(), now).unwrap();
        share.receive(&host.take_outgoing(), now).unwrap();
        let mut out = share.take_outgoing();
        let last = out.len() - 1;
        out[last] ^= 1;
        assert_eq!(host.receive(&out, now), Err(RunError::Crypto));
        assert_eq!(host.offer(), None);
    }

    #[test]
    fn the_password_keeps_leading_zeros() {
        // 7 and 000007 are the same number; 7 and 70 are not.
        let now = Instant::now();
        let mut host = Run::host(7, ANN, now);
        let mut share = Run::share(7, ANN, b"o".to_vec(), now);
        exchange(&mut host, &mut share, now).unwrap();
        assert!(host.offer().is_some());
    }
}
