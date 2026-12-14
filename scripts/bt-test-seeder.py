"""Local BitTorrent test harness: UDP tracker + seeder peer serving one
small file, and writes a .torrent pointing at the tracker.

Usage: python scripts/bt-test-seeder.py <out.torrent> [tracker_port] [peer_port]
Then:  diffract download <out.torrent> --folder <dir>
The seeder serves until killed. File content is deterministic.
"""
import hashlib
import socket
import struct
import sys
import threading

OUT = sys.argv[1] if len(sys.argv) > 1 else "test.torrent"
TRACKER_PORT = int(sys.argv[2]) if len(sys.argv) > 2 else 39090
PEER_PORT = int(sys.argv[3]) if len(sys.argv) > 3 else 39091

CONTENT = (b"Diffract BitTorrent smoke test!\n" * 200)[:7000]
PIECE_LEN = 16384
PIECES = [hashlib.sha1(CONTENT[i:i + PIECE_LEN]).digest() for i in range(0, len(CONTENT), PIECE_LEN)]
PEER_ID = b"-PY0001-SEEDER00001"[:20].ljust(20, b"0")

def benc(v):
    if isinstance(v, int):
        return b"i" + str(v).encode() + b"e"
    if isinstance(v, bytes):
        return str(len(v)).encode() + b":" + v
    if isinstance(v, str):
        b = v.encode()
        return str(len(b)).encode() + b":" + b
    if isinstance(v, list):
        return b"l" + b"".join(benc(x) for x in v) + b"e"
    if isinstance(v, dict):
        items = sorted(v.items(), key=lambda kv: kv[0].encode() if isinstance(kv[0], str) else kv[0])
        return b"d" + b"".join(benc(k) + benc(val) for k, val in items) + b"e"
    raise TypeError(type(v))

def make_torrent():
    info = {
        "name": "bt-hello.txt",
        "piece length": PIECE_LEN,
        "length": len(CONTENT),
        "pieces": b"".join(PIECES),
    }
    root = {
        "announce": f"udp://127.0.0.1:{TRACKER_PORT}",
        "info": info,
    }
    info_bytes = benc(info)
    data = benc(root)
    with open(OUT, "wb") as f:
        f.write(data)
    return hashlib.sha1(info_bytes).digest()

INFO_HASH = make_torrent()
print(f"torrent written: {OUT} info_hash={INFO_HASH.hex()} size={len(CONTENT)}", flush=True)
print(f"magnet: magnet:?xt=urn:btih:{INFO_HASH.hex()}&tr=udp://127.0.0.1:{TRACKER_PORT}", flush=True)

# Raw info-dict bytes for BEP-9 metadata serving.
with open(OUT, "rb") as _f:
    _data = _f.read()
def _extract_info(data):
    pos = data.find(b"4:info")
    start = pos + 6
    depth = 0
    i = start
    while i < len(data):
        c = data[i]
        if c in (ord('l'), ord('d')):
            depth += 1
            i += 1
        elif c == ord('e'):
            depth -= 1
            i += 1
            if depth == 0:
                return data[start:i]
        elif c == ord('i'):
            i = data.find(b"e", i) + 1
        elif 48 <= c <= 57:
            j = data.find(b":", i)
            ln = int(data[i:j])
            i = j + 1 + ln
        else:
            i += 1
    return data[start:]

INFO_BYTES = _extract_info(_data)

def tracker_loop():
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind(("127.0.0.1", TRACKER_PORT))
    print(f"tracker on {TRACKER_PORT}", flush=True)
    while True:
        data, addr = sock.recvfrom(2048)
        if len(data) < 16:
            continue
        conn_id, action, trans = struct.unpack(">QII", data[:16])
        if action == 0:  # connect
            sock.sendto(struct.pack(">IIQ", 0, trans, 0x1122334455667788), addr)
        elif action == 1:  # announce
            interval = 30
            peer = socket.inet_aton("127.0.0.1") + struct.pack(">H", PEER_PORT)
            resp = struct.pack(">IIIII", 1, trans, interval, 0, 1) + peer
            sock.sendto(resp, addr)

def send_msg(conn, mid, payload=b""):
    conn.sendall(struct.pack(">I", 1 + len(payload)) + bytes([mid]) + payload)

def read_exact(conn, n):
    buf = b""
    while len(buf) < n:
        chunk = conn.recv(n - len(buf))
        if not chunk:
            raise ConnectionError("closed")
        buf += chunk
    return buf

def serve_peer(conn):
    try:
        # handshake
        hs = read_exact(conn, 68)
        assert hs[0] == 19 and hs[1:20] == b"BitTorrent protocol"
        reserved = bytearray(8)
        reserved[5] = 0x10  # extension protocol
        conn.sendall(bytes([19]) + b"BitTorrent protocol" + bytes(reserved) + INFO_HASH + PEER_ID)
        # bitfield: all pieces
        nbits = len(PIECES)
        bf = bytearray((nbits + 7) // 8)
        for i in range(nbits):
            bf[i // 8] |= 0x80 >> (i % 8)
        send_msg(conn, 5, bytes(bf))
        send_msg(conn, 1)  # unchoke
        while True:
            hdr = read_exact(conn, 4)
            (ln,) = struct.unpack(">I", hdr)
            if ln == 0:
                continue
            body = read_exact(conn, ln)
            mid = body[0]
            if mid == 6:  # request
                idx, begin, length = struct.unpack(">III", body[1:13])
                start = idx * PIECE_LEN + begin
                data = CONTENT[start:start + length]
                send_msg(conn, 7, struct.pack(">II", idx, begin) + data)
            elif mid == 20:  # extended
                ext_id = body[1] if len(body) > 1 else 0
                payload = body[2:]
                if ext_id == 0:
                    hs_dict = benc({"m": {"ut_metadata": 1}, "metadata_size": len(INFO_BYTES)})
                    send_msg(conn, 20, bytes([0]) + hs_dict)
                elif ext_id == 1:
                    # parse piece number from bencoded request dict
                    piece = 0
                    key = payload.find(b"5:piecei")
                    if key >= 0:
                        end = payload.find(b"e", key + 8)
                        piece = int(payload[key + 8:end])
                    chunk = INFO_BYTES[piece * 16384:(piece + 1) * 16384]
                    resp_dict = benc({"msg_type": 1, "piece": piece, "total_size": len(INFO_BYTES)})
                    send_msg(conn, 20, bytes([1]) + resp_dict + chunk)
            elif mid == 4:  # have
                pass
            elif mid in (0, 1, 2, 3, 8, 9):
                pass
    except Exception as e:
        print(f"peer done: {e}", flush=True)
    finally:
        conn.close()

def peer_loop():
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("127.0.0.1", PEER_PORT))
    srv.listen(5)
    print(f"seeder peer on {PEER_PORT}", flush=True)
    while True:
        conn, addr = srv.accept()
        print(f"peer connected from {addr}", flush=True)
        threading.Thread(target=serve_peer, args=(conn,), daemon=True).start()

threading.Thread(target=tracker_loop, daemon=True).start()
peer_loop()
