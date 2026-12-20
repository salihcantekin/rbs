# libsrt capture for the receiver's known-answer tests

`libsrt-capture.txt` holds SRT packets captured once from libsrt, so the
receiver's handshake and crypto are checked against the real implementation in
the normal test suite, with no network and no `ffmpeg` (ADR-0275, Consequences).

## How it was made

On 2026-12-20, on Linux with `ffmpeg` 6.1.1 (Ubuntu package) linked to libsrt
1.5.3 (`libsrt-gnutls.so.1.5`):

```sh
mkdir /tmp/srtcap && cd /tmp/srtcap
python3 -I /path/to/crates/rbs-srt/tests/fixtures/capture.py /tmp/srtcap/out.txt
cp /tmp/srtcap/out.txt crates/rbs-srt/tests/fixtures/libsrt-capture.txt
```

`capture.py` uses the Python standard library only and is written apart from
the Rust code. It plays a minimal SRT peer on loopback and records what libsrt
sends:

1. **ffmpeg as caller** (`passphrase=rbs-fixture-passphrase`, `pbkeylen=16`,
   `streamid=fixture-stream`, `latency=200 ms`) to the script as listener: the
   induction, the conclusion (HSREQ, SID, KMREQ) and the first four encrypted data
   packets (`caller_*`). The script's listener id is `0x11223344` and its cookie
   `0x2A2A2A2A`; the tests patch the cookie and destination id to the receiver's.
2. **ffmpeg as listener** (same passphrase, `latency=120 ms`) with the script as
   caller, sending the key material libsrt made in step 1 (so libsrt accepts it
   and encrypts with that key): libsrt's induction answer, its conclusion answer
   (HSRSP, KMRSP) and three encrypted data packets (`listener_*`). The script's
   caller id is `0x0ABCDEF0` and its ISN `0x01020304`.
3. **ffmpeg as caller with a key refresh** (`kmrefreshrate=40`,
   `kmpreannounce=10`): the handshake, two packets with the even key, the KMREQ
   carrying both keys, and two packets with the odd key (`refresh_*`).

Each line is `label hex`; lines starting with `#` are comments. The payload is
MPEG-2 video in MPEG-TS from ffmpeg's `testsrc`, so a correct decryption gives
188-byte packets that start with `0x47`.

## Tests that use it

- `src/crypto/tests.rs`: PBKDF2 and the RFC 3394 unwrap of libsrt's key
  material, AES-CTR decryption of every captured data packet, the key refresh
  across the even/odd switch, and the key material written back byte for byte.
- `src/recv/tests/fixture.rs`: the receiver as listener accepts libsrt's
  encrypted caller handshake (and refuses it for a wrong passphrase or stream
  id), answers with HSRSP and KMRSP as libsrt does, and releases the decrypted
  packets; as caller, its handshake is laid out like libsrt's and it accepts
  libsrt's listener answers.

To capture again (another libsrt version), rerun the script and update the
labels the tests read if libsrt's behaviour changed.
