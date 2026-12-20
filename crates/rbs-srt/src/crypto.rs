//! SRT payload encryption as libsrt's HaiCrypt does it (the SRT protocol draft,
//! draft-sharabayko-srt, sections 3.2.2 and 6): AES-CTR with 128, 192 or 256-bit
//! stream keys, the key-encrypting key derived from the passphrase with
//! PBKDF2-HMAC-SHA1 (2048 iterations, the last 8 bytes of the salt), and the stream
//! keys wrapped with AES key wrap (RFC 3394) in a key material message (KMREQ and
//! KMRSP). Pure functions and small value types; no I/O, nothing logged, and no
//! secret in `Debug` output.
//!
//! A failed unwrap (the integrity check of RFC 3394) is [`CryptoError::BadSecret`],
//! never a panic: a wrong passphrase and a forged message look the same.

use aes::cipher::{BlockCipherEncrypt, InnerIvInit, KeyInit, StreamCipher};
use aes::{Aes128, Aes192, Aes256};

/// Bytes of the salt in a key material message (libsrt always sends 16).
pub(crate) const SALT_LEN: usize = 16;
/// PBKDF2 iterations (HaiCrypt's `HAICRYPT_PBKDF2_ITER_CNT`).
pub(crate) const PBKDF2_ITERATIONS: u32 = 2048;
/// PBKDF2 uses the last 8 bytes of the salt (`HAICRYPT_PBKDF2_SALT_LEN`).
pub(crate) const PBKDF2_SALT_LEN: usize = 8;
/// The integrity check value RFC 3394 prepends to wrapped keys.
pub(crate) const WRAP_OVERHEAD: usize = 8;
/// Longest stream key (AES-256).
pub(crate) const MAX_KEY: usize = 32;
/// Bytes of the fixed part of a key material message.
const KM_HEADER: usize = 16;

/// Key material message constants (draft section 3.2.2).
mod km {
    /// Version 1, packet type 2 (key material).
    pub(super) const VERSION_TYPE: u8 = 0x12;
    /// The `Sign` field: "HAI" as a PnP vendor id.
    pub(super) const SIGN: [u8; 2] = [0x20, 0x29];
    /// Cipher 2: AES-CTR.
    pub(super) const CIPHER_CTR: u8 = 2;
    /// Stream encapsulation 2: MPEG-TS/SRT.
    pub(super) const SE_SRT: u8 = 2;
}

/// Which stream keys a message or packet uses: the `KK` bits.
pub(crate) mod kk {
    pub(crate) const EVEN: u8 = 1;
    pub(crate) const ODD: u8 = 2;
    pub(crate) const BOTH: u8 = 3;
}

/// A stream key length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyLength {
    /// AES-128 (`pbkeylen` 16), libsrt's default.
    Aes128,
    /// AES-192 (`pbkeylen` 24).
    Aes192,
    /// AES-256 (`pbkeylen` 32).
    Aes256,
}

impl KeyLength {
    /// Key bytes.
    pub const fn bytes(self) -> usize {
        match self {
            Self::Aes128 => 16,
            Self::Aes192 => 24,
            Self::Aes256 => 32,
        }
    }

    /// The length with `bytes` key bytes.
    pub const fn from_bytes(bytes: usize) -> Option<Self> {
        match bytes {
            16 => Some(Self::Aes128),
            24 => Some(Self::Aes192),
            32 => Some(Self::Aes256),
            _ => None,
        }
    }

    /// The handshake's encryption field: key bytes / 8.
    pub(crate) const fn code(self) -> u16 {
        (self.bytes() / 8) as u16
    }
}

/// Why key material was not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CryptoError {
    /// The message is malformed (lengths, version, sign).
    Malformed,
    /// A cipher or encapsulation this receiver does not take (not AES-CTR).
    Unsupported,
    /// The integrity check of the unwrap failed: a wrong passphrase.
    BadSecret,
    /// No random bytes from the OS.
    NoEntropy,
}

/// A source of random bytes: the OS in the adapter, a seeded generator in tests.
pub trait Entropy: Send {
    /// Fills `buf`; `false` when no random bytes are available.
    fn fill(&mut self, buf: &mut [u8]) -> bool;
}

/// Random bytes from the operating system.
#[derive(Debug, Default, Clone, Copy)]
pub struct OsEntropy;

impl Entropy for OsEntropy {
    fn fill(&mut self, buf: &mut [u8]) -> bool {
        getrandom::fill(buf).is_ok()
    }
}

/// A parsed key material message, by value .
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct KeyMaterial {
    /// Which keys the message carries ([`kk`]).
    pub kk: u8,
    pub salt: [u8; SALT_LEN],
    pub key_length: KeyLength,
    wrapped: [u8; WRAP_OVERHEAD + 2 * MAX_KEY],
    wrapped_len: usize,
}

impl std::fmt::Debug for KeyMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyMaterial")
            .field("kk", &self.kk)
            .field("key_length", &self.key_length)
            .finish_non_exhaustive()
    }
}

impl KeyMaterial {
    /// Reads a key material message (the content of a KMREQ or KMRSP), checking
    /// every length against the slice.
    pub(crate) fn parse(msg: &[u8]) -> Result<Self, CryptoError> {
        if msg.len() < KM_HEADER {
            return Err(CryptoError::Malformed);
        }
        if msg[0] != km::VERSION_TYPE || msg[1..3] != km::SIGN {
            return Err(CryptoError::Malformed);
        }
        let kk = msg[3] & 0x3;
        if kk == 0 {
            return Err(CryptoError::Malformed);
        }
        if msg[8] != km::CIPHER_CTR || msg[9] != 0 {
            return Err(CryptoError::Unsupported);
        }
        let salt_len = usize::from(msg[14]) * 4;
        let key_len = usize::from(msg[15]) * 4;
        let key_length = KeyLength::from_bytes(key_len).ok_or(CryptoError::Malformed)?;
        if salt_len != SALT_LEN {
            return Err(CryptoError::Malformed);
        }
        let keys = if kk == kk::BOTH { 2 } else { 1 };
        let wrapped_len = WRAP_OVERHEAD + keys * key_len;
        if msg.len() != KM_HEADER + salt_len + wrapped_len {
            return Err(CryptoError::Malformed);
        }
        let mut salt = [0; SALT_LEN];
        salt.copy_from_slice(&msg[KM_HEADER..KM_HEADER + SALT_LEN]);
        let mut wrapped = [0; WRAP_OVERHEAD + 2 * MAX_KEY];
        wrapped[..wrapped_len].copy_from_slice(&msg[KM_HEADER + SALT_LEN..]);
        Ok(Self {
            kk,
            salt,
            key_length,
            wrapped,
            wrapped_len,
        })
    }

    /// Appends the message, as libsrt writes it (`KEKI` 0, AES-CTR, SE 2).
    pub(crate) fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&[km::VERSION_TYPE, km::SIGN[0], km::SIGN[1], self.kk]);
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&[km::CIPHER_CTR, 0, km::SE_SRT, 0]);
        out.extend_from_slice(&[
            0,
            0,
            (SALT_LEN / 4) as u8,
            (self.key_length.bytes() / 4) as u8,
        ]);
        out.extend_from_slice(&self.salt);
        out.extend_from_slice(self.wrapped());
    }

    /// Bytes of the message.
    pub(crate) fn len(&self) -> usize {
        KM_HEADER + SALT_LEN + self.wrapped_len
    }

    fn wrapped(&self) -> &[u8] {
        &self.wrapped[..self.wrapped_len]
    }

    /// Wraps `keys` (one key, or the even then the odd key for [`kk::BOTH`]) with
    /// the key-encrypting key of `passphrase` and `salt`.
    pub(crate) fn seal(
        passphrase: &[u8],
        salt: [u8; SALT_LEN],
        key_length: KeyLength,
        kk: u8,
        keys: &[u8],
    ) -> Self {
        let kek = Kek::derive(passphrase, &salt, key_length);
        let mut wrapped = [0; WRAP_OVERHEAD + 2 * MAX_KEY];
        let wrapped_len = kek.wrap(keys, &mut wrapped);
        Self {
            kk,
            salt,
            key_length,
            wrapped,
            wrapped_len,
        }
    }
}

/// The key-encrypting key, derived from the passphrase.
pub(crate) enum Kek {
    Aes128(aes_kw::KwAes128),
    Aes192(aes_kw::KwAes192),
    Aes256(aes_kw::KwAes256),
}

impl Kek {
    /// PBKDF2-HMAC-SHA1 over the passphrase with the last 8 salt bytes. This is the
    /// expensive step (about a millisecond), run once per salt.
    pub(crate) fn derive(passphrase: &[u8], salt: &[u8; SALT_LEN], len: KeyLength) -> Self {
        let mut key = [0_u8; MAX_KEY];
        let key = &mut key[..len.bytes()];
        pbkdf2::pbkdf2_hmac::<sha1::Sha1>(
            passphrase,
            &salt[SALT_LEN - PBKDF2_SALT_LEN..],
            PBKDF2_ITERATIONS,
            key,
        );
        let kek = Self::from_key(key);
        key.fill(0);
        // `key` has `len.bytes()` bytes, a valid AES key length, so `from_key`
        // always succeeds; the fallback is unreachable.
        kek.unwrap_or_else(|| Self::Aes128(aes_kw::KwAes128::new(&[0; 16].into())))
    }

    /// The key-encrypting key `key` itself (16, 24 or 32 bytes).
    pub(crate) fn from_key(key: &[u8]) -> Option<Self> {
        match key.len() {
            16 => aes_kw::KwAes128::new_from_slice(key).ok().map(Self::Aes128),
            24 => aes_kw::KwAes192::new_from_slice(key).ok().map(Self::Aes192),
            32 => aes_kw::KwAes256::new_from_slice(key).ok().map(Self::Aes256),
            _ => None,
        }
    }

    /// Wraps `keys` (a multiple of 8 bytes, 16 to 64) into `out`; returns the
    /// wrapped length (`keys.len() + 8`), or 0 if `keys` cannot be wrapped.
    pub(crate) fn wrap(&self, keys: &[u8], out: &mut [u8]) -> usize {
        let done = match self {
            Self::Aes128(kw) => kw.wrap_key(keys, out).map(<[u8]>::len),
            Self::Aes192(kw) => kw.wrap_key(keys, out).map(<[u8]>::len),
            Self::Aes256(kw) => kw.wrap_key(keys, out).map(<[u8]>::len),
        };
        done.unwrap_or(0)
    }

    /// Unwraps `wrapped` into `out`; returns the key bytes, or `BadSecret` when
    /// the integrity check fails.
    pub(crate) fn unwrap(&self, wrapped: &[u8], out: &mut [u8]) -> Result<usize, CryptoError> {
        let done = match self {
            Self::Aes128(kw) => kw.unwrap_key(wrapped, out).map(<[u8]>::len),
            Self::Aes192(kw) => kw.unwrap_key(wrapped, out).map(<[u8]>::len),
            Self::Aes256(kw) => kw.unwrap_key(wrapped, out).map(<[u8]>::len),
        };
        done.map_err(|_| CryptoError::BadSecret)
    }
}

/// A stream key with its expanded AES schedule.
#[derive(Clone)]
pub(crate) enum StreamKey {
    Aes128(Aes128),
    Aes192(Aes192),
    Aes256(Aes256),
}

impl std::fmt::Debug for StreamKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StreamKey(..)")
    }
}

impl StreamKey {
    /// The key of `bytes` (16, 24 or 32 bytes).
    pub(crate) fn new(bytes: &[u8]) -> Option<Self> {
        match bytes.len() {
            16 => Aes128::new_from_slice(bytes).ok().map(Self::Aes128),
            24 => Aes192::new_from_slice(bytes).ok().map(Self::Aes192),
            32 => Aes256::new_from_slice(bytes).ok().map(Self::Aes256),
            _ => None,
        }
    }

    /// Encrypts or decrypts (the same in CTR mode) the payload of the packet with
    /// sequence number `seq`. The IV is the first 112 bits of the salt XOR the
    /// packet index at bytes 10 to 13, with a 16-bit block counter from 0
    /// (`hcrypt_SetCtrIV`).
    pub(crate) fn apply(&self, salt: &[u8; SALT_LEN], seq: u32, payload: &mut [u8]) {
        let mut iv = [0_u8; 16];
        iv[10..14].copy_from_slice(&seq.to_be_bytes());
        for (b, s) in iv[..14].iter_mut().zip(salt) {
            *b ^= s;
        }
        match self {
            Self::Aes128(c) => ctr_apply(c, &iv, payload),
            Self::Aes192(c) => ctr_apply(c, &iv, payload),
            Self::Aes256(c) => ctr_apply(c, &iv, payload),
        }
    }
}

fn ctr_apply<C>(cipher: &C, iv: &[u8; 16], payload: &mut [u8])
where
    C: BlockCipherEncrypt<BlockSize = aes::cipher::consts::U16> + Clone,
{
    let core = ctr::CtrCore::<C, ctr::flavors::Ctr128BE>::inner_iv_init(cipher.clone(), iv.into());
    let mut ctr = ctr::Ctr128BE::<C>::from_core(core);
    ctr.apply_keystream(payload);
}

/// The receiver's keys: the passphrase, the key-encrypting key of the current
/// salt, and the even and odd stream keys. Key refresh (a KMREQ with a new key
/// while the old one is still in use) keeps both until the sender switches.
pub(crate) struct RxKeys {
    passphrase: Box<[u8]>,
    kek: Option<([u8; SALT_LEN], KeyLength, Kek)>,
    salt: [u8; SALT_LEN],
    even: Option<StreamKey>,
    odd: Option<StreamKey>,
}

impl std::fmt::Debug for RxKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RxKeys")
            .field("even", &self.even.is_some())
            .field("odd", &self.odd.is_some())
            .finish_non_exhaustive()
    }
}

impl RxKeys {
    pub(crate) fn new(passphrase: &[u8]) -> Self {
        Self {
            passphrase: passphrase.into(),
            kek: None,
            salt: [0; SALT_LEN],
            even: None,
            odd: None,
        }
    }

    /// Makes fresh key material as the caller does (the initiator creates the
    /// key in handshake version 5): a random salt and one random even key.
    pub(crate) fn generate(
        &mut self,
        key_length: KeyLength,
        entropy: &mut dyn Entropy,
    ) -> Result<KeyMaterial, CryptoError> {
        let mut salt = [0; SALT_LEN];
        let mut key = [0; MAX_KEY];
        let key = &mut key[..key_length.bytes()];
        if !entropy.fill(&mut salt) || !entropy.fill(key) {
            return Err(CryptoError::NoEntropy);
        }
        let km = KeyMaterial::seal(&self.passphrase, salt, key_length, kk::EVEN, key);
        self.salt = salt;
        self.even = StreamKey::new(key);
        self.odd = None;
        key.fill(0);
        Ok(km)
    }

    /// Whether accepting `km` runs the key derivation (PBKDF2): its salt or key
    /// length differs from the cached key-encrypting key's.
    pub(crate) fn needs_derivation(&self, km: &KeyMaterial) -> bool {
        !self
            .kek
            .as_ref()
            .is_some_and(|(salt, len, _)| *salt == km.salt && *len == km.key_length)
    }

    /// Installs the keys of a key material message. The key-encrypting key is
    /// derived only when the salt or length changed (a refresh keeps the salt).
    pub(crate) fn accept(&mut self, km: &KeyMaterial) -> Result<(), CryptoError> {
        if self.needs_derivation(km) {
            let kek = Kek::derive(&self.passphrase, &km.salt, km.key_length);
            self.kek = Some((km.salt, km.key_length, kek));
        }
        let Some((_, _, kek)) = &self.kek else {
            return Err(CryptoError::BadSecret);
        };
        let mut plain = [0_u8; 2 * MAX_KEY];
        let n = kek.unwrap(km.wrapped(), &mut plain)?;
        let len = km.key_length.bytes();
        let keys = &plain[..n];
        let (even, odd) = match km.kk {
            kk::EVEN => (Some(keys), None),
            kk::ODD => (None, Some(keys)),
            _ if n == 2 * len => (Some(&keys[..len]), Some(&keys[len..])),
            _ => return Err(CryptoError::Malformed),
        };
        if km.salt != self.salt {
            // A new salt makes the keys of the old one useless.
            self.even = None;
            self.odd = None;
            self.salt = km.salt;
        }
        if let Some(k) = even {
            self.even = StreamKey::new(k);
        }
        if let Some(k) = odd {
            self.odd = StreamKey::new(k);
        }
        plain.fill(0);
        Ok(())
    }

    /// Decrypts a payload sent with key `kk` ([`kk::EVEN`] or [`kk::ODD`]); `false`
    /// when that key is not known.
    pub(crate) fn decrypt(&self, kk_bits: u8, seq: u32, payload: &mut [u8]) -> bool {
        let key = match kk_bits {
            kk::EVEN => self.even.as_ref(),
            kk::ODD => self.odd.as_ref(),
            _ => None,
        };
        match key {
            Some(key) => {
                key.apply(&self.salt, seq, payload);
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests;
