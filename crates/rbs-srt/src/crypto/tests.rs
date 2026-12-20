#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::packet::{self, hs};
use crate::test_fixtures::{self as fx, decode};

/// The key material message of a handshake's KMREQ or KMRSP extension.
fn km_of(handshake: &[u8], kind: u16) -> KeyMaterial {
    let control = packet::parse_control(handshake).unwrap();
    let (_, content) = packet::extensions(control.cif)
        .find(|(k, _)| *k == kind)
        .unwrap();
    KeyMaterial::parse(content).unwrap()
}

/// Decrypts a captured data packet's payload in place.
fn decrypt(keys: &RxKeys, pkt: &[u8]) -> Vec<u8> {
    let seq = u32::from_be_bytes([pkt[0], pkt[1], pkt[2], pkt[3]]);
    let kk_bits = (pkt[4] >> 3) & 0x3;
    let mut payload = pkt[16..].to_vec();
    assert!(
        keys.decrypt(kk_bits, seq, &mut payload),
        "key {kk_bits} known"
    );
    payload
}

#[test]
fn rfc3394_test_vectors() {
    // RFC 3394 section 4.1: 128-bit key data with a 128-bit KEK.
    let kek = Kek::from_key(&decode("000102030405060708090a0b0c0d0e0f")).unwrap();
    let key = decode("00112233445566778899aabbccddeeff");
    let mut out = [0; 24];
    assert_eq!(kek.wrap(&key, &mut out), 24);
    assert_eq!(
        out.to_vec(),
        decode("1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5")
    );
    let mut back = [0; 16];
    assert_eq!(kek.unwrap(&out, &mut back), Ok(16));
    assert_eq!(back.to_vec(), key);
    // Section 4.3: 128-bit key data with a 256-bit KEK.
    let kek256 = Kek::from_key(&decode(
        "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
    ))
    .unwrap();
    assert_eq!(kek256.wrap(&key, &mut out), 24);
    assert_eq!(
        out.to_vec(),
        decode("64e8c3f9ce0f5ba263e9777905818a2a93c8191e7d6e8ae7")
    );
    // Section 4.6: 256-bit key data with a 256-bit KEK.
    let key256 = decode("00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f");
    let mut out = [0; 40];
    assert_eq!(kek256.wrap(&key256, &mut out), 40);
    assert_eq!(
        out.to_vec(),
        decode("28c9f404c4b810f4cbccb35cfb87f8263f5786e2d80ed326cbc7f0e71a99f43bfb988b9b7a02dd21")
    );
    // A changed byte fails the integrity check: a rejection, not a panic.
    out[5] ^= 1;
    let mut back = [0; 32];
    assert_eq!(kek256.unwrap(&out, &mut back), Err(CryptoError::BadSecret));
    // Section 4.2: 192-bit KEK.
    let kek192 =
        Kek::from_key(&decode("000102030405060708090a0b0c0d0e0f1011121314151617")).unwrap();
    let mut out = [0; 24];
    kek192.wrap(&key, &mut out);
    assert_eq!(
        out.to_vec(),
        decode("96778b25ae6ca435f92b5b97c050aed2468ab8a17ad84e5d")
    );
}

#[test]
fn pbkdf2_hmac_sha1_test_vectors() {
    // RFC 6070.
    let mut out = [0; 20];
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(b"password", b"salt", 2, &mut out);
    assert_eq!(
        out.to_vec(),
        decode("ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957")
    );
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(b"password", b"salt", 4096, &mut out);
    assert_eq!(
        out.to_vec(),
        decode("4b007901b765489abead49d926f721d065a429c1")
    );
    let mut out = [0; 25];
    pbkdf2::pbkdf2_hmac::<sha1::Sha1>(
        b"passwordPASSWORDpassword",
        b"saltSALTsaltSALTsaltSALTsaltSALTsalt",
        4096,
        &mut out,
    );
    assert_eq!(
        out.to_vec(),
        decode("3d2eec4fe41c849b80c8d83662c0e44a8b291a964cf2f07038")
    );
}

#[test]
fn ctr_iv_is_the_salt_xor_the_packet_index() {
    // The IV for sequence number 0x01020304 and a salt of 0x10..0x1f: bytes 10 to
    // 13 carry the index, the last two the block counter.
    let salt: [u8; 16] = core::array::from_fn(|i| 0x10 + i as u8);
    let key = StreamKey::new(&[7; 16]).unwrap();
    let mut a = [0_u8; 48];
    key.apply(&salt, 0x0102_0304, &mut a);
    // The same keystream from the IV computed by hand, through the block cipher.
    let mut iv = salt;
    iv[10] ^= 1;
    iv[11] ^= 2;
    iv[12] ^= 3;
    iv[13] ^= 4;
    iv[14] = 0;
    iv[15] = 0;
    let aes = Aes128::new_from_slice(&[7; 16]).unwrap();
    for (block, chunk) in a.chunks(16).enumerate() {
        let mut b = iv;
        b[15] = block as u8;
        let mut blk = b.into();
        aes.encrypt_block(&mut blk);
        assert_eq!(chunk, &blk[..], "block {block}");
    }
}

#[test]
fn libsrt_caller_key_material_decrypts_its_packets() {
    let conclusion = fx::one("caller_conclusion");
    let h = packet::Handshake::parse(packet::parse_control(&conclusion).unwrap().cif).unwrap();
    assert_eq!(h.encryption, KeyLength::Aes128.code(), "pbkeylen 16");
    let km = km_of(&conclusion, hs::CMD_KMREQ);
    assert_eq!((km.kk, km.key_length), (kk::EVEN, KeyLength::Aes128));
    // The message is written back byte for byte.
    let mut again = Vec::new();
    km.write(&mut again);
    let control = packet::parse_control(&conclusion).unwrap();
    let raw = packet::extensions(control.cif)
        .find(|(k, _)| *k == hs::CMD_KMREQ)
        .unwrap()
        .1;
    assert_eq!(again, raw);
    assert_eq!(km.len(), raw.len());

    let mut keys = RxKeys::new(fx::PASSPHRASE);
    keys.accept(&km).unwrap();
    for pkt in fx::all("caller_data") {
        assert!(fx::is_ts(&decrypt(&keys, &pkt)));
    }
    let mut wrong = RxKeys::new(b"not-the-passphrase");
    assert_eq!(wrong.accept(&km), Err(CryptoError::BadSecret));
}

#[test]
fn libsrt_listener_answers_with_the_key_and_encrypts_with_it() {
    let caller = km_of(&fx::one("caller_conclusion"), hs::CMD_KMREQ);
    let answer = km_of(&fx::one("listener_conclusion"), hs::CMD_KMRSP);
    assert_eq!(answer, caller, "libsrt echoes the accepted key material");
    let mut keys = RxKeys::new(fx::PASSPHRASE);
    keys.accept(&answer).unwrap();
    for pkt in fx::all("listener_data") {
        assert!(fx::is_ts(&decrypt(&keys, &pkt)));
    }
}

#[test]
fn key_refresh_continues_across_the_switch() {
    let mut keys = RxKeys::new(fx::PASSPHRASE);
    keys.accept(&km_of(&fx::one("refresh_conclusion"), hs::CMD_KMREQ))
        .unwrap();
    for pkt in fx::all("refresh_data") {
        assert!(fx::is_ts(&decrypt(&keys, &pkt)));
    }
    let kmreq = fx::one("refresh_kmreq");
    let control = packet::parse_control(&kmreq).unwrap();
    assert_eq!(control.kind, packet::ctrl::EXT);
    let km = KeyMaterial::parse(control.cif).unwrap();
    assert_eq!(km.kk, kk::BOTH, "pre-announced: even and odd");
    keys.accept(&km).unwrap();
    for pkt in fx::all("refresh_data") {
        assert!(fx::is_ts(&decrypt(&keys, &pkt)), "even key still works");
    }
    let odd = fx::all("refresh_data_odd");
    assert!(!odd.is_empty());
    for pkt in odd {
        let payload = decrypt(&keys, &pkt);
        assert_eq!(payload[0], 0x47);
        assert_eq!(payload.len() % 188, 0);
    }
}

#[test]
fn seal_and_accept_round_trip_every_length() {
    for len in [KeyLength::Aes128, KeyLength::Aes192, KeyLength::Aes256] {
        let mut tx = RxKeys::new(b"0123456789abc");
        let mut entropy = crate::recv::tests::Seeded(len.bytes() as u64);
        let km = tx.generate(len, &mut entropy).unwrap();
        let mut wire = Vec::new();
        km.write(&mut wire);
        let parsed = KeyMaterial::parse(&wire).unwrap();
        let mut rx = RxKeys::new(b"0123456789abc");
        rx.accept(&parsed).unwrap();
        let mut payload = [0x47_u8; 188];
        assert!(tx.decrypt(kk::EVEN, 9, &mut payload));
        assert_ne!(payload[0], 0x47);
        assert!(rx.decrypt(kk::EVEN, 9, &mut payload));
        assert_eq!(payload, [0x47; 188]);
        assert!(!rx.decrypt(kk::ODD, 9, &mut payload), "no odd key yet");
    }
}

#[test]
fn malformed_key_material_is_refused() {
    let km = km_of(&fx::one("caller_conclusion"), hs::CMD_KMREQ);
    let mut wire = Vec::new();
    km.write(&mut wire);
    for cut in 0..wire.len() {
        assert!(KeyMaterial::parse(&wire[..cut]).is_err(), "cut at {cut}");
    }
    let mut longer = wire.clone();
    longer.extend_from_slice(&[0; 4]);
    assert_eq!(KeyMaterial::parse(&longer), Err(CryptoError::Malformed));
    let mut gcm = wire.clone();
    gcm[8] = 3;
    assert_eq!(KeyMaterial::parse(&gcm), Err(CryptoError::Unsupported));
    let mut bad_len = wire.clone();
    bad_len[15] = 5;
    assert_eq!(KeyMaterial::parse(&bad_len), Err(CryptoError::Malformed));
    let mut no_keys = wire;
    no_keys[3] = 0;
    assert_eq!(KeyMaterial::parse(&no_keys), Err(CryptoError::Malformed));
}
