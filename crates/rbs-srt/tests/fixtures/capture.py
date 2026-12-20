#!/usr/bin/env python3
"""Captures SRT handshakes and encrypted data packets from ffmpeg (libsrt) for the
known-answer tests of the rbs-srt receiver (ADR-0275). Standard library only, written
independently of the Rust code: it plays a minimal SRT peer and records the bytes
libsrt sends. See README.md in this folder for how the fixtures were made.

Usage: python3 -I capture.py OUT_FILE
"""

import socket
import struct
import subprocess
import sys
import time

FFMPEG = "/usr/bin/ffmpeg"
PASSPHRASE = "rbs-fixture-passphrase"
STREAM_ID = "fixture-stream"
LISTENER_ID = 0x11223344
COOKIE = 0x2A2A2A2A


def words(b, i):
    return struct.unpack(">I", b[i * 4:i * 4 + 4])[0]


def header(kind, info, ts, dest, subtype=0):
    return struct.pack(">IIII", 0x80000000 | (kind << 16) | subtype, info, ts, dest)


def hs_cif(version, enc, ext, isn, kind, sid, cookie):
    return struct.pack(">IIIIIIII", version, (enc << 16) | ext, isn, 1500, 8192, kind,
                       sid, cookie) + struct.pack("<I", 0x0100007F) + b"\0" * 12


def extensions(cif):
    rest = cif[48:]
    while len(rest) >= 4:
        head = struct.unpack(">I", rest[:4])[0]
        n = (head & 0xFFFF) * 4
        yield head >> 16, rest[4:4 + n]
        rest = rest[4 + n:]


def source_args():
    return ["-hide_banner", "-loglevel", "error", "-re", "-f", "lavfi", "-i",
            "testsrc=size=160x120:rate=25", "-t", "30", "-c:v", "mpeg2video", "-g", "25",
            "-f", "mpegts"]


def capture_caller(out, refresh):
    """ffmpeg is the SRT caller; this script is the listener."""
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind(("127.0.0.1", 0))
    sock.settimeout(10)
    port = sock.getsockname()[1]
    url = (f"srt://127.0.0.1:{port}?passphrase={PASSPHRASE}&pbkeylen=16"
           f"&streamid={STREAM_ID}&latency=200000")
    if refresh:
        url += "&kmrefreshrate=40&kmpreannounce=10"
    proc = subprocess.Popen([FFMPEG] + source_args() + [url])
    prefix = "refresh_" if refresh else "caller_"
    data = 0
    odd_seen = 0
    try:
        while True:
            pkt, addr = sock.recvfrom(2048)
            w0 = words(pkt, 0)
            if w0 & 0x80000000 == 0:
                kk = (words(pkt, 1) >> 27) & 3
                data += 1
                if refresh:
                    if kk == 2 and odd_seen < 2:
                        odd_seen += 1
                        out.write(f"{prefix}data_odd {pkt.hex()}\n")
                    elif data <= 2:
                        out.write(f"{prefix}data {pkt.hex()}\n")
                    if odd_seen >= 2:
                        return
                else:
                    out.write(f"{prefix}data {pkt.hex()}\n")
                    if data >= 4:
                        return
                continue
            kind = (w0 >> 16) & 0x7FFF
            if kind == 0:
                cif = pkt[16:]
                caller_id = words(cif, 6)
                if words(cif, 5) == 1:
                    out.write(f"{prefix}induction {pkt.hex()}\n")
                    reply = header(0, 0, 100, caller_id) + hs_cif(
                        5, 0, 0x4A17, words(cif, 2), 1, LISTENER_ID, COOKIE)
                    sock.sendto(reply, addr)
                elif words(cif, 5) == 0xFFFFFFFF:
                    out.write(f"{prefix}conclusion {pkt.hex()}\n")
                    km = next(c for t, c in extensions(cif) if t == 3)
                    reply = header(0, 0, 200, caller_id) + hs_cif(
                        5, 0, 0x3, words(cif, 2), 0xFFFFFFFF, LISTENER_ID, 0)
                    reply += struct.pack(">IIII", (2 << 16) | 3, 0x00010503, 0x3F,
                                         (200 << 16) | 200)
                    reply += struct.pack(">I", (4 << 16) | (len(km) // 4)) + km
                    sock.sendto(reply, addr)
            elif kind == 0x7FFF:
                subtype = w0 & 0xFFFF
                if subtype == 3:
                    out.write(f"{prefix}kmreq {pkt.hex()}\n")
                    reply = header(0x7FFF, 0, 300, words(pkt, 3) and caller_id, 4) + pkt[16:]
                    sock.sendto(reply, addr)
    finally:
        proc.kill()
        proc.wait()
        sock.close()


def capture_listener(out, km):
    """ffmpeg is the SRT listener (and sender); this script is the caller. It sends
    the key material libsrt made in the caller capture: same passphrase, so libsrt
    accepts it and encrypts with that key."""
    probe = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    probe.bind(("127.0.0.1", 0))
    port = probe.getsockname()[1]
    probe.close()
    url = f"srt://127.0.0.1:{port}?mode=listener&passphrase={PASSPHRASE}&latency=120000"
    proc = subprocess.Popen([FFMPEG] + source_args() + [url])
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.settimeout(0.2)
    own_id = 0x0ABCDEF0
    isn = 0x01020304
    dest = ("127.0.0.1", port)
    try:
        answer = None
        for _ in range(50):
            sock.sendto(header(0, 0, 10, 0) + hs_cif(4, 0, 2, isn, 1, own_id, 0), dest)
            try:
                answer, _ = sock.recvfrom(2048)
                break
            except (socket.timeout, ConnectionRefusedError):
                time.sleep(0.1)
        out.write(f"listener_induction {answer.hex()}\n")
        cookie = words(answer[16:], 7)
        conclusion = header(0, 0, 20, 0) + hs_cif(5, 2, 0x3, isn, 0xFFFFFFFF, own_id, cookie)
        conclusion += struct.pack(">IIII", (1 << 16) | 3, 0x00010503, 0x3F, (120 << 16) | 120)
        conclusion += struct.pack(">I", (3 << 16) | (len(km) // 4)) + km
        sock.sendto(conclusion, dest)
        data = 0
        while data < 3:
            pkt, _ = sock.recvfrom(2048)
            if words(pkt, 0) & 0x80000000 == 0:
                data += 1
                out.write(f"listener_data {pkt.hex()}\n")
            elif (words(pkt, 0) >> 16) & 0x7FFF == 0 and words(pkt[16:], 5) == 0xFFFFFFFF:
                out.write(f"listener_conclusion {pkt.hex()}\n")
    finally:
        proc.kill()
        proc.wait()
        sock.close()


def main():
    path = sys.argv[1]
    with open(path, "w") as out:
        out.write(f"# Captured from {FFMPEG} with passphrase {PASSPHRASE!r}, stream id "
                  f"{STREAM_ID!r}. Made by capture.py; see README.md.\n")
        capture_caller(out, refresh=False)
        out.flush()
        km = None
        with open(path) as back:
            for line in back:
                if line.startswith("caller_conclusion "):
                    pkt = bytes.fromhex(line.split()[1])
                    km = next(c for t, c in extensions(pkt[16:]) if t == 3)
        capture_listener(out, km)
        capture_caller(out, refresh=True)


if __name__ == "__main__":
    main()
